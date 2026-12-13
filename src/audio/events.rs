use super::*;
use windows::{
    core::{implement, Ref, BOOL, PCWSTR},
    Win32::Foundation::PROPERTYKEY,
};

#[implement(IAudioSessionNotification, IMMNotificationClient)]
pub(super) struct Watch(pub Sender<Event>);
impl IAudioSessionNotification_Impl for Watch_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        let _ = self.0.send(Event::Scan);
        Ok(())
    }
}
impl Watch_Impl {
    fn devices(&self) -> Result<()> {
        let _ = self.0.send(Event::Devices);
        Ok(())
    }
}
impl IMMNotificationClient_Impl for Watch_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.devices()
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.devices()
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.devices()
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender {
            self.devices()
        } else {
            Ok(())
        }
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
pub(super) struct Change(pub Sender<Event>, pub Key);
impl IAudioSessionEvents_Impl for Change_Impl {
    fn OnSimpleVolumeChanged(&self, _: f32, mute: BOOL, ctx: *const GUID) -> Result<()> {
        if unsafe { ctx.as_ref() } != Some(&CONTEXT) {
            let _ = self.0.send(Event::Manual(self.1.clone(), mute.as_bool()));
        }
        Ok(())
    }
    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        if state == AudioSessionStateExpired {
            let _ = self.0.send(Event::Scan);
        }
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        let _ = self.0.send(Event::Scan);
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
}
