#![allow(non_snake_case, dead_code)]

use crate::backend::rating::Rating;

pub struct Conductor;

impl Conductor {
    pub fn judgeNote(arr: &[Rating], diff: f32) -> Rating {
        if arr.is_empty() {
            return Rating::new("shit", f32::INFINITY);
        }

        for rating in arr.iter().take(arr.len().saturating_sub(1)) {
            if diff <= rating.hitWindow {
                return rating.clone();
            }
        }

        arr[arr.len() - 1].clone()
    }

    pub fn calculateCrochet(bpm: f32) -> f32 {
        if bpm <= 0.0 {
            return 600.0;
        }
        (60.0 / bpm) * 1000.0
    }
}

#[cfg(test)]
mod tests {
    use super::Conductor;
    use crate::backend::rating::Rating;
    use crate::states::client_prefs::ClientPrefsData;

    #[test]
    fn judge_note_uses_psych_rating_windows_and_order() {
        let ratings = Rating::loadDefault(&ClientPrefsData::default());

        assert_eq!(Conductor::judgeNote(&ratings, 0.0).name, "sick");
        assert_eq!(Conductor::judgeNote(&ratings, 45.0).name, "sick");
        assert_eq!(Conductor::judgeNote(&ratings, 45.1).name, "good");
        assert_eq!(Conductor::judgeNote(&ratings, 90.1).name, "bad");
        assert_eq!(Conductor::judgeNote(&ratings, 135.1).name, "shit");
    }

    #[test]
    fn crochet_is_calculated_from_bpm() {
        assert!((Conductor::calculateCrochet(120.0) - 500.0).abs() < 0.001);
        assert!((Conductor::calculateCrochet(100.0) - 600.0).abs() < 0.001);
    }
}
