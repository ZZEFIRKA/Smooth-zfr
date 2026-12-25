//! Absolute player volume and pending UI state.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Only Spotify Connect devices that advertise and accept absolute-volume commands.
    Web(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Display<'a> {
    Adjustable(&'a Source, u8),
    ReadOnly(u8),
    Unavailable,
}
pub fn display(adjustable: Option<&(Source, u8)>, reported: Option<u8>) -> Display<'_> {
    if let Some((source, value)) = adjustable {
        Display::Adjustable(source, *value)
    } else if let Some(value) = reported {
        Display::ReadOnly(value)
    } else {
        Display::Unavailable
    }
}

/// Native accessibility ranges may use 0–1, 0–100, or another scale.
pub fn target(min: f64, max: f64, percent: u8) -> Option<f64> {
    let width = max - min;
    (min.is_finite() && max.is_finite() && width.is_finite() && width > 0.0).then(|| {
        min + width * (f64::from(percent.min(100)) / 100.0)
    })
}

pub fn percent(min: f64, max: f64, value: f64) -> Option<u8> {
    target(min, max, 100)?;
    value.is_finite().then(|| (((value - min) / (max - min)).clamp(0.0, 1.0) * 100.0).round() as u8)
}

#[derive(Default)]
pub struct Edit {
    draft: Option<(Source, u8)>,
    pending: Option<(u64, Source, u8)>,
    last_nonzero: Option<(Source, u8)>,
}
impl Edit {
    pub fn shown(&self, source: &Source, actual: u8) -> u8 {
        self.draft
            .as_ref()
            .filter(|(device, _)| device == source)
            .map(|(_, value)| *value)
            .or_else(|| self.pending.as_ref().filter(|(_, device, _)| device == source).map(|(_, _, value)| *value))
            .unwrap_or(actual)
    }
    pub fn preview(&mut self, source: Source, fraction: f32) {
        self.draft = percent(0.0, 1.0, f64::from(fraction)).map(|value| (source, value));
    }
    pub fn take(&mut self) -> Option<(Source, u8)> {
        self.draft.take()
    }
    pub fn sent(&mut self, id: u64, source: Source, percent: u8, actual: u8) {
        let remember = if percent > 0 { percent } else { self.shown(&source, actual) };
        if remember > 0 {
            self.last_nonzero = Some((source.clone(), remember));
        }
        self.pending = Some((id, source, percent));
    }
    pub fn finished(&mut self, id: u64) -> bool {
        if self.pending.as_ref().is_some_and(|(expected, _, _)| *expected == id) {
            self.pending = None;
            true
        } else {
            false
        }
    }
    pub fn unmute(&self, source: &Source) -> u8 {
        self.last_nonzero.as_ref().filter(|(device, _)| device == source).map_or(25, |(_, value)| *value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_is_absolute_across_native_ranges() {
        assert_eq!(target(0.0, 100.0, 25), Some(25.0));
        assert_eq!(target(0.0, 1.0, 25), Some(0.25));
        assert_eq!(target(10.0, 90.0, 25), Some(30.0));
        assert_eq!(target(0.0, 100.0, 255), Some(100.0));
        assert_eq!(target(100.0, 100.0, 25), None);
        assert_eq!(target(100.0, 0.0, 25), None);
        assert_eq!(target(0.0, f64::INFINITY, 25), None);
        assert_eq!(percent(10.0, 90.0, 30.0), Some(25));
        assert_eq!(percent(0.0, 1.0, f64::NAN), None);
    }

    #[test]
    fn native_report_alone_never_offers_a_writable_volume_slider() {
        assert_eq!(display(None, Some(20)), Display::ReadOnly(20));
        assert_eq!(display(None, None), Display::Unavailable);
        let web = (Source::Web("speaker".into()), 30);
        assert_eq!(display(Some(&web), Some(20)), Display::Adjustable(&web.0, 30));
    }

    #[test]
    fn preview_and_ack_are_independent_of_actual_volume() {
        let mut edit = Edit::default();
        let device = Source::Web("speaker".into());
        let other = Source::Web("other".into());
        edit.preview(device.clone(), 0.75);
        assert_eq!(edit.shown(&device, 20), 75);
        assert_eq!(edit.shown(&other, 20), 20);
        assert_eq!(edit.take(), Some((device.clone(), 75)));
        edit.sent(1, device.clone(), 75, 20);
        assert_eq!(edit.shown(&device, 20), 75);
        edit.sent(2, device.clone(), 0, 20);
        assert_eq!(edit.unmute(&device), 75);
        assert_eq!(edit.unmute(&other), 25);
        assert!(!edit.finished(1));
        assert_eq!(edit.shown(&device, 75), 0);
        assert!(edit.finished(2));
        assert_eq!(edit.shown(&device, 0), 0);
    }
}
