#![allow(non_snake_case, dead_code)]

use crate::states::client_prefs::ClientPrefsData;

#[derive(Clone, Debug)]
pub struct Rating {
    pub name: String,
    pub image: String,
    pub hitWindow: f32,
    pub ratingMod: f32,
    pub score: i32,
    pub noteSplash: bool,
    pub hits: i32,
}

impl Rating {
    pub fn new(name: &str, hit_window: f32) -> Self {
        Self {
            name: name.to_string(),
            image: name.to_string(),
            hitWindow: hit_window,
            ratingMod: 1.0,
            score: 350,
            noteSplash: true,
            hits: 0,
        }
    }

    pub fn loadDefault(client_prefs: &ClientPrefsData) -> Vec<Self> {
        let sick = Self::new("sick", client_prefs.sickWindow);

        let mut good = Self::new("good", client_prefs.goodWindow);
        good.ratingMod = 0.67;
        good.score = 200;
        good.noteSplash = false;

        let mut bad = Self::new("bad", client_prefs.badWindow);
        bad.ratingMod = 0.34;
        bad.score = 100;
        bad.noteSplash = false;

        let mut shit = Self::new("shit", f32::INFINITY);
        shit.ratingMod = 0.0;
        shit.score = 50;
        shit.noteSplash = false;

        vec![sick, good, bad, shit]
    }
}

#[cfg(test)]
mod tests {
    use super::Rating;
    use crate::states::client_prefs::ClientPrefsData;

    #[test]
    fn default_rating_values_match_psych() {
        let prefs = ClientPrefsData::default();
        let ratings = Rating::loadDefault(&prefs);

        assert_eq!(ratings.len(), 4);
        assert_eq!(ratings[0].name, "sick");
        assert_eq!(ratings[0].score, 350);
        assert_eq!(ratings[0].ratingMod, 1.0);

        assert_eq!(ratings[1].name, "good");
        assert_eq!(ratings[1].score, 200);
        assert_eq!(ratings[1].ratingMod, 0.67);
        assert!(!ratings[1].noteSplash);

        assert_eq!(ratings[2].name, "bad");
        assert_eq!(ratings[2].score, 100);
        assert_eq!(ratings[2].ratingMod, 0.34);

        assert_eq!(ratings[3].name, "shit");
        assert_eq!(ratings[3].score, 50);
        assert_eq!(ratings[3].ratingMod, 0.0);
    }
}
