use whatlang::{Detector, Lang};

use super::types::LangTag;

pub const MIN_LETTERS: usize = 20;
pub const REJECT_CONFIDENCE: f64 = 0.5;

pub struct EnglishCheck {
    detector: Detector,
}

impl Default for EnglishCheck {
    fn default() -> Self {
        Self::new()
    }
}

fn letters(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphabetic()).count()
}

impl EnglishCheck {
    pub fn new() -> Self {
        Self {
            detector: Detector::with_allowlist(vec![Lang::Eng, Lang::Spa]),
        }
    }

    pub fn detect_lang(&self, text: &str) -> LangTag {
        if letters(text) < MIN_LETTERS {
            return LangTag::und();
        }
        match self.detector.detect(text) {
            Some(info) if info.confidence() >= REJECT_CONFIDENCE => match info.lang() {
                Lang::Eng => LangTag::new("en"),
                Lang::Spa => LangTag::new("es"),
                _ => Ok(LangTag::und()),
            }
            .unwrap_or_else(|_| LangTag::und()),
            _ => LangTag::und(),
        }
    }
}

pub fn detect_lang(text: &str) -> LangTag {
    EnglishCheck::new().detect_lang(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EN: [&str; 15] = [
        "Works as a nurse and enjoys long evening walks along the river",
        "Close friend since university who often visits on weekends",
        "Feels anxious before big meetings and tries to breathe slowly",
        "Wants to finish the half marathon training plan by the end of spring",
        "Weekly routine of cooking dinner together on Sunday evenings",
        "Moved to a smaller apartment closer to the office last year",
        "Her brother lives abroad and they talk on the phone every month",
        "Struggles with sleep when work deadlines pile up during the week",
        "A quiet cafe near the park where the morning is usually peaceful",
        "Plans a trip to the mountains with the whole family this summer",
        "Keeps a small notebook to track how the day went each evening",
        "Supportive manager who gives honest feedback after every project",
        "Prefers to read before bed instead of scrolling on the phone",
        "Daily stretching session that helps with the back pain after work",
        "Morning run",
    ];

    const ES: [&str; 10] = [
        "Trabaja como enfermera y disfruta de los largos paseos por el rio",
        "Amiga cercana desde la universidad que suele visitar los fines de semana",
        "Se siente ansiosa antes de las reuniones importantes y respira despacio",
        "Quiere terminar el plan de entrenamiento para la media maraton esta primavera",
        "Rutina semanal de cocinar la cena juntos los domingos por la noche",
        "Se mudo a un apartamento mas pequeno cerca de la oficina el ano pasado",
        "Su hermano vive en el extranjero y hablan por telefono todos los meses",
        "Le cuesta dormir cuando se acumulan las fechas de entrega en el trabajo",
        "Una cafeteria tranquila cerca del parque donde la manana suele ser serena",
        "Planea un viaje a la montana con toda la familia este verano",
    ];

    #[test]
    fn detects_document_language() {
        assert_eq!(detect_lang(EN[0]).as_str(), "en");
        assert_eq!(detect_lang(ES[0]).as_str(), "es");
        assert_eq!(detect_lang("Hi there").as_str(), "und");
    }
}
