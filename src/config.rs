use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};
use windows_sys::Win32::System::Threading::*;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
#[repr(u32)]
pub enum Priority {
    Idle = IDLE_PRIORITY_CLASS,
    BelowNormal = BELOW_NORMAL_PRIORITY_CLASS,
    Normal = NORMAL_PRIORITY_CLASS,
    AboveNormal = ABOVE_NORMAL_PRIORITY_CLASS,
    High = HIGH_PRIORITY_CLASS,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tuning {
    pub boost: Option<bool>,
    pub eco: Option<bool>,
    pub io: Option<u32>,
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Choice {
    #[serde(skip)]
    pub name: String,
    pub sets: Vec<usize>,
    pub affinity: Vec<usize>,
    pub priority: Option<Priority>,
    pub excluded: bool,
    pub tuning: Tuning,
}
impl Choice {
    pub fn empty(&self) -> bool {
        self.sets.is_empty()
            && self.affinity.is_empty()
            && self.priority.is_none()
            && !self.excluded
            && self.tuning == Tuning::default()
    }
    pub fn cpu(&self, ids: &[u32]) -> Result<Rule, String> {
        if self
            .sets
            .iter()
            .chain(&self.affinity)
            .any(|&i| i >= ids.len())
            || (!self.affinity.is_empty() && self.sets.iter().any(|i| !self.affinity.contains(i)))
        {
            return Err("CPU 범위 또는 Affinity를 확인하세요.".into());
        }
        let mut sets: Vec<_> = self.sets.iter().map(|i| ids[*i]).collect();
        sets.sort_unstable();
        sets.dedup();
        Ok(Rule {
            sets,
            mask: self.affinity.iter().fold(0, |mask, i| mask | 1usize << i),
        })
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema: u32,
    pub balance: bool,
    pub total: u32,
    pub per_process: u32,
    pub restore: u32,
    pub delay_ms: u32,
    pub min_ms: u32,
    pub max_ms: u32,
    pub profiles: BTreeMap<String, Choice>,
    #[serde(default)]
    pub paused: bool,
}
impl Default for Config {
    fn default() -> Self {
        serde_json::from_str(include_str!("../settings.json")).unwrap()
    }
}
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Rule {
    pub sets: Vec<u32>,
    pub mask: usize,
}
#[derive(Default)]
pub struct Rules {
    pub cpu: BTreeMap<String, Rule>,
    pub paths: std::collections::BTreeSet<String>,
}
impl Rules {
    pub fn key<'a>(
        &self,
        cfg: &Config,
        p: &'a crate::process::Process,
        path: &'a mut Option<String>,
    ) -> &'a str {
        if self.paths.contains(&p.name) {
            let full = path.get_or_insert_with(|| p.path().unwrap_or_default().to_lowercase());
            if cfg.profiles.contains_key(full) {
                return full;
            }
        }
        &p.name
    }
}
pub fn valid_name(s: &str) -> bool {
    let file = Path::new(s);
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
    (!s.contains(['\\', ':'])
        || (file.is_absolute() && s.as_bytes().get(1) == Some(&b':') && !s[2..].contains(':')))
        && !name.is_empty()
        && s.len() <= 4096
        && !s.chars().any(char::is_control)
        && !s.contains(['/', '*', '?', '"', '<', '>', '|'])
}
pub fn basename(s: &str) -> &str {
    s.rsplit('\\').next().unwrap_or(s)
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let length = fs::metadata(path).map_err(|e| e.to_string())?.len();
        if length > 1048576 {
            return Err("설정이 1 MB를 초과합니다.".into());
        }
        let data = fs::read_to_string(path).map_err(|e| e.to_string())?;
        Self::parse(data.trim_start_matches('\u{feff}'))
    }
    pub fn parse(s: &str) -> Result<Self, String> {
        let mut c: Self = if let Ok(c) = serde_json::from_str(s) {
            c
        } else {
            Legacy::convert(s)?
        };
        for (k, v) in &mut c.profiles {
            v.name = k.clone();
            for list in [&mut v.affinity, &mut v.sets] {
                list.sort_unstable();
                list.dedup();
            }
        }
        Ok(c)
    }
    pub fn rules(&self, ids: &[u32]) -> Result<Rules, String> {
        if self.schema != 1 || self.profiles.len() > 4096 {
            return Err("지원하지 않는 규칙 형식입니다.".into());
        }
        if !(1..=100).contains(&self.total)
            || !(1..=100).contains(&self.per_process)
            || !(1..=self.per_process).contains(&self.restore)
            || (self.max_ms != 0 && self.max_ms < self.min_ms)
        {
            return Err("ProBalance 설정을 확인하세요.".into());
        }
        let mut rules = Rules::default();
        for (name, c) in &self.profiles {
            if !valid_name(name)
                || name != &name.to_lowercase()
                || c.tuning.io.is_some_and(|n| n > 2)
                || c.empty()
            {
                return Err("실행 파일 또는 규칙을 확인하세요.".into());
            }
            if name.contains('\\') {
                rules.paths.insert(basename(name).into());
            }
            if !c.sets.is_empty() || !c.affinity.is_empty() {
                rules.cpu.insert(name.clone(), c.cpu(ids)?);
            }
        }
        Ok(rules)
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let data = serde_json::to_vec_pretty(self)?;
        if data.len() > 1048576 {
            return Err(std::io::Error::other("1 MB limit"));
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, data)?;
        fs::rename(tmp, path)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Legacy {
    cpu_sets: String,
    affinity: String,
    exclusions: String,
    #[serde(default)]
    priorities: BTreeMap<String, Priority>,
    balance: bool,
    total: u32,
    per_process: u32,
    restore: u32,
    delay_ms: u32,
    min_ms: u32,
    max_ms: u32,
}
impl Legacy {
    fn convert(s: &str) -> Result<Config, String> {
        let old: Self = serde_json::from_str(s).map_err(|_| "잘못된 설정 파일입니다.")?;
        let mut c = Config {
            schema: 1,
            profiles: BTreeMap::new(),
            paused: false,
            balance: old.balance,
            total: old.total,
            per_process: old.per_process,
            restore: old.restore,
            delay_ms: old.delay_ms,
            min_ms: old.min_ms,
            max_ms: old.max_ms,
        };
        for (data, soft) in [(old.cpu_sets, true), (old.affinity, false)] {
            for line in data.lines().filter(|s| !s.trim().is_empty()) {
                let (name, spec) = line.split_once('=').ok_or("CPU 규칙 형식 오류")?;
                let rule = c.profiles.entry(name.trim().to_lowercase()).or_default();
                let list = if soft {
                    &mut rule.sets
                } else {
                    &mut rule.affinity
                };
                if !list.is_empty() {
                    return Err("중복 CPU 규칙".into());
                }
                let bits = mask(spec, 64).ok_or("CPU 번호 오류")?;
                list.extend((0..64).filter(|i| bits & (1usize << i) != 0));
            }
        }
        for name in old
            .exclusions
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            c.profiles.entry(name.to_lowercase()).or_default().excluded = true
        }
        for (name, p) in old.priorities {
            c.profiles.entry(name.to_lowercase()).or_default().priority = Some(p)
        }
        Ok(c)
    }
}
fn mask(spec: &str, count: usize) -> Option<usize> {
    let number = |n: &str| n.trim().parse::<usize>().ok().filter(|&i| i < count);
    let mut bits = 0;
    for part in spec.split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b) = (number(a)?, number(b)?);
        if a > b {
            return None;
        }
        for cpu in a..=b {
            bits |= 1usize << cpu;
        }
    }
    Some(bits)
}

#[cfg(test)]
pub fn fixture() -> Config {
    Config::parse(r#"{"cpu_sets":"sample.exe = 0-1","affinity":"","balance":true,"total":10,"per_process":7,"restore":3,"delay_ms":900,"min_ms":4200,"max_ms":0,"exclusions":""}"#).unwrap()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean_defaults_and_legacy() {
        let c = Config::default();
        assert!(c.rules(&[0]).unwrap().cpu.is_empty() && !c.balance);
        let mut c = fixture();
        assert_eq!(c.rules(&[73, 97]).unwrap().cpu["sample.exe"].sets, [73, 97]);
        assert!(c.rules(&[73]).is_err());
        c.profiles.get_mut("sample.exe").unwrap().affinity = vec![0];
        assert!(c.rules(&[73, 97]).is_err());
        assert_eq!(mask("63", 64), Some(1usize << 63));
        assert!(valid_name(r"c:\apps\a,b=1.exe"));
        assert!(!valid_name(r"..\test.exe"));
    }
}
