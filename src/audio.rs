mod events;
pub mod guard;

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
};
use windows::{
    core::{Interface, Result, GUID, PWSTR},
    Win32::{Media::Audio::*, System::Com::*},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    Background,
    Always,
    Allow,
}
impl Policy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Background => "백그라운드 음소거",
            Self::Always => "항상 음소거",
            Self::Allow => "음소거 예외",
        }
    }
}
pub fn name(s: &str) -> String {
    let s = s.rsplit('\\').next().unwrap_or(s).trim();
    if s.to_ascii_lowercase().ends_with(".exe") {
        s[..s.len() - 4].to_string()
    } else {
        s.to_string()
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Target {
    pub name: String,
    pub policy: Policy,
    #[serde(default)]
    pub volume: Option<u8>,
    #[serde(default)]
    pub note: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub enabled: bool,
    pub targets: Vec<Target>,
    pub limit: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            targets: Vec::new(),
            limit: 64,
        }
    }
}
impl Config {
    pub fn index(&self, app: &str) -> Option<usize> {
        let key = app.to_lowercase();
        self.targets
            .iter()
            .position(|t| t.name.to_lowercase() == key)
    }
    fn valid(&self) -> bool {
        (1..=100).contains(&self.limit)
            && self.targets.len() <= 100
            && self.targets.iter().enumerate().all(|(i, t)| {
                t.name.len() <= 1024
                    && crate::config::valid_name(&t.name)
                    && !t.name.contains('\\')
                    && self.index(&t.name) == Some(i)
                    && t.volume.is_none_or(|v| v <= 100)
                    && t.note.len() <= 1024
            })
    }
}
#[derive(Clone, Copy, Default)]
pub struct State {
    pub foreground: bool,
    pub muted: bool,
    pub owned: bool,
    pub volume: u8,
    pub manual: bool,
}
#[derive(Default, Clone)]
pub struct Live {
    pub apps: HashMap<String, State>,
    pub error: bool,
}
#[derive(Default)]
pub struct Control {
    pub config: Config,
    pub invalid: bool,
    live: Arc<Mutex<Live>>,
    worker: Option<Worker>,
}
struct Worker {
    tx: Sender<Event>,
    handle: thread::JoinHandle<()>,
    hook: HWINEVENTHOOK,
}
thread_local! {static PORT:std::cell::RefCell<Option<Sender<Event>>>=const{std::cell::RefCell::new(None)};}
unsafe extern "system" fn focus(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    PORT.with_borrow(|p| {
        if let Some(tx) = p {
            let _ = tx.send(Event::Focus);
        }
    });
}
impl Control {
    pub fn load(&mut self) {
        match fs::read(crate::startup::local("audio.json")) {
            Ok(data) => match serde_json::from_slice::<Config>(&data) {
                Ok(c) if c.valid() => {
                    self.config = c;
                    self.sync();
                }
                _ => self.invalid = true,
            },
            Err(e) => self.invalid = e.kind() != std::io::ErrorKind::NotFound,
        }
    }
    pub fn live(&self) -> Live {
        self.live.lock().unwrap().clone()
    }
    pub fn save(&mut self, c: Config) -> bool {
        if self.invalid || !c.valid() {
            return false;
        }
        let path = crate::startup::local("audio.json");
        let tmp = path.with_extension("json.tmp");
        let Ok(data) = serde_json::to_vec_pretty(&c) else {
            return false;
        };
        if fs::write(&tmp, data)
            .and_then(|_| fs::rename(tmp, path))
            .is_err()
        {
            return false;
        }
        self.config = c;
        self.sync();
        true
    }
    pub fn toggle(&mut self) -> bool {
        let mut c = self.config.clone();
        c.enabled = !c.enabled;
        self.save(c)
    }
    pub fn preview(&self, v: Option<(String, u8)>) {
        if let Some(w) = &self.worker {
            let _ = w.tx.send(Event::Preview(v));
        }
    }
    pub fn focus_changed(&self) {
        if let Some(w) = &self.worker {
            if w.hook.is_null() {
                let _ = w.tx.send(Event::Focus);
            }
        }
    }
    pub fn stop(&mut self) {
        if let Some(w) = self.worker.take() {
            if !w.hook.is_null() {
                unsafe {
                    UnhookWinEvent(w.hook);
                }
            }
            PORT.set(None);
            let _ = w.tx.send(Event::Stop);
            let _ = w.handle.join();
            *self.live.lock().unwrap() = Live::default();
        }
    }
    fn sync(&mut self) {
        if !self.config.enabled || self.config.targets.is_empty() {
            self.stop();
            return;
        }
        if let Some(w) = &self.worker {
            if !w.handle.is_finished() && w.tx.send(Event::Update(self.config.clone())).is_ok() {
                return;
            }
            self.stop();
        }
        let (tx, rx) = mpsc::channel();
        let observer = tx.clone();
        let live = self.live.clone();
        let cfg = self.config.clone();
        let handle = thread::spawn(move || unsafe {
            if com(|| listen(observer, rx, cfg, &live)).is_err() {
                live.lock().unwrap().error = true;
            }
        });
        PORT.set(Some(tx.clone()));
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                std::ptr::null_mut(),
                Some(focus),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        self.worker = Some(Worker { tx, handle, hook });
    }
}
unsafe fn com(f: impl FnOnce() -> Result<()>) -> Result<()> {
    CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    let r = f();
    CoUninitialize();
    r
}

enum Event {
    Update(Config),
    Devices,
    Scan,
    Focus,
    Manual(Key, bool),
    Preview(Option<(String, u8)>),
    Stop,
}
const CONTEXT: GUID = GUID::from_u128(0x3f2fd91d_d70c_41a0_9abf_5237d5dce08e);
#[derive(Clone, Hash, PartialEq, Eq, Serialize, Deserialize)]
struct Key {
    device: String,
    instance: String,
    pid: u32,
    created: u64,
    path: String,
}

unsafe fn string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0.cast()));
    s
}
struct Endpoint {
    id: String,
    manager: IAudioSessionManager2,
    watcher: Option<IAudioSessionNotification>,
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        if let Some(w) = &self.watcher {
            unsafe {
                let _ = self.manager.UnregisterSessionNotification(w);
            }
        }
    }
}
unsafe fn endpoints(
    devices: &IMMDeviceEnumerator,
    watch: Option<&IAudioSessionNotification>,
) -> Result<Vec<Endpoint>> {
    let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
    let mut endpoints = Vec::new();
    for i in 0..list.GetCount()? {
        let Ok(dev) = list.Item(i) else { continue };
        let Ok(id) = dev.GetId() else { continue };
        let id = string(id);
        let Ok(manager) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            continue;
        };
        if let Some(w) = watch {
            manager.RegisterSessionNotification(w)?;
        }
        endpoints.push(Endpoint {
            id,
            manager,
            watcher: watch.cloned(),
        });
    }
    Ok(endpoints)
}
unsafe fn enumerate(
    endpoints: &[Endpoint],
    mut visit: impl FnMut(Key, IAudioSessionControl2, ISimpleAudioVolume),
) {
    for ep in endpoints {
        let Ok(all) = ep.manager.GetSessionEnumerator() else {
            continue;
        };
        for i in 0..all.GetCount().unwrap_or(0) {
            let Ok(s) = all
                .GetSession(i)
                .and_then(|s| s.cast::<IAudioSessionControl2>())
            else {
                continue;
            };
            if s.GetState().ok() == Some(AudioSessionStateExpired) {
                continue;
            }
            let Ok(pid) = s.GetProcessId() else { continue };
            if pid == 0 {
                continue;
            }
            let Some((created, path)) = crate::process::identity(pid) else {
                continue;
            };
            let Ok(instance) = s.GetSessionInstanceIdentifier() else {
                continue;
            };
            let instance = string(instance);
            if instance.is_empty() {
                continue;
            }
            let Ok(volume) = s.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            visit(
                Key {
                    device: ep.id.clone(),
                    instance,
                    pid,
                    created,
                    path,
                },
                s,
                volume,
            )
        }
    }
}
struct Session {
    control: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
    listener: IAudioSessionEvents,
    app: String,
    owned: bool,
    manual: bool,
    applied: Option<u8>,
    policy: Policy,
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = self
                .control
                .UnregisterAudioSessionNotification(&self.listener);
        }
    }
}
impl Session {
    unsafe fn release(&mut self, key: &Key, guard: &mut guard::Guard) -> bool {
        if !self.owned {
            return true;
        }
        if self.volume.GetMute().is_ok_and(|v| !v.as_bool())
            || self.volume.SetMute(false, &CONTEXT).is_ok()
        {
            self.owned = false;
            guard.forget(key);
            return true;
        }
        false
    }
    unsafe fn apply(
        &mut self,
        key: &Key,
        guard: &mut guard::Guard,
        target: &Target,
        fg: Option<&str>,
        preview: Option<u8>,
    ) -> Result<State> {
        let active = fg == Some(&self.app);
        if (active && self.policy == Policy::Background) || self.policy != target.policy {
            self.manual = false;
        }
        self.policy = target.policy;
        let desired = preview.or(target.volume);
        if desired != self.applied {
            if let Some(v) = desired {
                self.volume.SetMasterVolume(v as f32 / 100., &CONTEXT)?;
            }
            self.applied = desired;
        }
        let mut muted = self.volume.GetMute()?.as_bool();
        if self.owned && !muted {
            self.owned = false;
            self.manual = !active || self.policy == Policy::Always;
            guard.forget(key);
        }
        let mute = preview.is_none()
            && match self.policy {
                Policy::Allow => false,
                Policy::Always => true,
                Policy::Background => {
                    if fg.is_none() {
                        self.owned
                    } else {
                        !active
                    }
                }
            };
        if !mute && self.owned {
            if !self.release(key, guard) {
                return Err(windows::core::Error::from_thread());
            }
            muted = false;
        } else if mute && !muted && !self.manual {
            guard.arm(key)?;
            if let Err(e) = self.volume.SetMute(true, &CONTEXT) {
                guard.forget(key);
                return Err(e);
            }
            self.owned = true;
            muted = true;
        }
        Ok(State {
            foreground: active,
            muted,
            owned: self.owned,
            manual: self.manual,
            volume: (self.volume.GetMasterVolume()? * 100.).round() as u8,
        })
    }
}
unsafe fn listen(
    tx: Sender<Event>,
    rx: Receiver<Event>,
    mut config: Config,
    live: &Mutex<Live>,
) -> Result<()> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let observer: IAudioSessionNotification = events::Watch(tx.clone()).into();
    let client: IMMNotificationClient = observer.cast()?;
    devices.RegisterEndpointNotificationCallback(&client)?;
    let mut sessions = HashMap::<Key, Session>::new();
    let mut guard = guard::Guard::default();
    let mut outputs = Vec::new();
    let mut preview: Option<(String, u8)> = None;
    let mut event = Event::Devices;
    loop {
        let mut scan = false;
        let mut view = Live::default();
        match event {
            Event::Stop => break,
            Event::Update(c) => {
                preview = None;
                config = c;
                scan = true;
            }
            Event::Devices => match endpoints(&devices, Some(&observer)) {
                Ok(v) => {
                    outputs = v;
                    scan = true;
                }
                Err(_) => view.error = true,
            },
            Event::Scan => scan = true,
            Event::Focus => {}
            Event::Preview(p) => preview = p,
            Event::Manual(k, muted) => {
                if let Some(s) = sessions.get_mut(&k) {
                    if !muted && s.owned {
                        guard.forget(&k);
                        s.owned = false;
                        s.manual = true;
                    }
                }
            }
        }
        if scan {
            let mut previous = std::mem::take(&mut sessions);
            enumerate(&outputs, |key, control, volume| {
                let app = name(&key.path).to_lowercase();
                let Some(i) = config.index(&app) else { return };
                let s = if let Some(old) = previous.remove(&key) {
                    old
                } else {
                    let listener: IAudioSessionEvents =
                        events::Change(tx.clone(), key.clone()).into();
                    if control.RegisterAudioSessionNotification(&listener).is_err() {
                        view.error = true;
                        return;
                    }
                    Session {
                        control,
                        volume,
                        listener,
                        app,
                        owned: false,
                        manual: false,
                        applied: None,
                        policy: config.targets[i].policy,
                    }
                };
                sessions.insert(key, s);
            });
            for (k, mut s) in previous {
                if !s.release(&k, &mut guard) {
                    view.error = true;
                }
            }
        }
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        let fg = crate::process::identity(pid).map(|(_, p)| name(&p).to_lowercase());
        for (k, s) in &mut sessions {
            let Some(i) = config.index(&s.app) else {
                continue;
            };
            let p = preview
                .as_ref()
                .filter(|(n, _)| n == &s.app)
                .map(|(_, v)| *v);
            match s.apply(k, &mut guard, &config.targets[i], fg.as_deref(), p) {
                Ok(state) => {
                    view.apps
                        .entry(s.app.clone())
                        .and_modify(|a| {
                            a.owned &= state.owned;
                            a.muted &= state.muted;
                            a.volume = a.volume.max(state.volume);
                            a.manual |= state.manual;
                        })
                        .or_insert(state);
                }
                Err(_) => view.error = true,
            }
        }
        *live.lock().unwrap() = view;
        let Ok(next) = rx.recv() else { break };
        event = next;
    }
    let _ = devices.UnregisterEndpointNotificationCallback(&client);
    for (k, s) in &mut sessions {
        s.release(k, &mut guard);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audio_profiles() {
        let mut c = Config::default();
        assert!(!c.enabled && c.targets.is_empty());
        let app = name(r"C:\Apps\Example.Player.ExE");
        assert_eq!(app, "Example.Player");
        c.targets.push(Target {
            name: app,
            volume: Some(0),
            policy: Policy::Background,
            note: "메모".into(),
        });
        let mut copy: Config = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        assert!(copy.valid());
        assert_eq!(copy.index("EXAMPLE.player"), Some(0));
        assert_eq!(copy.targets[0].volume, Some(0));
        let mut t = copy.targets[0].clone();
        t.name = t.name.to_lowercase();
        copy.targets.push(t);
        assert!(!copy.valid());
    }
}
