//! Messages about the PC's own battery. Silent on a desktop PC.
use crate::mixer::Notice;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

/// (plugged in, percent), or nothing when there is no battery.
pub fn read() -> Option<(bool, u8)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // 128 = no battery. 255 = unknown, which also has that bit set.
    (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then_some((s.ACLineStatus == 1, s.BatteryLifePercent))
}

#[derive(Default)]
pub struct Watch {
    plugged: Option<bool>,
    /// The lowest level already warned about.
    warned: Option<u8>,
}

impl Watch {
    pub fn check(&mut self, reading: Option<(bool, u8)>) -> Option<Notice> {
        let (plugged, percent) = reading?;
        let before = self.plugged.replace(plugged);
        if plugged {
            self.warned = None;
            return (before == Some(false)).then(|| Notice { icon: "\u{E83E}", text: format!("Charging  ·  {percent}%") });
        }
        let level = [10, 20].into_iter().find(|l| percent <= *l);
        if level.is_some_and(|l| self.warned.is_none_or(|w| l < w)) {
            self.warned = level;
            return Some(Notice { icon: "\u{E851}", text: format!("Battery low  ·  {percent}%") });
        }
        (before == Some(true)).then(|| Notice { icon: "\u{E83F}", text: format!("On battery  ·  {percent}%") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_once_per_level() {
        let mut w = Watch::default();
        let mut say = |plugged, percent| w.check(Some((plugged, percent))).map(|n| n.text).unwrap_or_default();
        assert_eq!(say(true, 50), "", "nothing at start-up");
        assert_eq!(say(false, 50), "On battery  ·  50%");
        assert_eq!(say(false, 20), "Battery low  ·  20%");
        assert_eq!(say(false, 19), "");
        assert_eq!(say(false, 10), "Battery low  ·  10%");
        assert_eq!(say(false, 9), "");
        assert_eq!(say(true, 9), "Charging  ·  9%");
        assert_eq!(say(false, 9), "Battery low  ·  9%");
        assert!(w.check(None).is_none());
    }
}
