//! Utilitaires de formatage lisible (tailles, débits, barres).

/// Formate un nombre d'octets en unités binaires (o, Kio, Mio, Gio, Tio).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["o", "Kio", "Mio", "Gio", "Tio"];
    if bytes < 1024 {
        return format!("{bytes} o");
    }
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if val >= 100.0 {
        format!("{val:.0} {}", UNITS[idx])
    } else if val >= 10.0 {
        format!("{val:.1} {}", UNITS[idx])
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}

/// Formate un delta signé (`+1.25 Gio`, `-420 Mio`).
pub fn format_signed_bytes(delta: i64) -> String {
    if delta == 0 {
        return "0 o".to_string();
    }
    let sign = if delta > 0 { '+' } else { '-' };
    format!("{sign}{}", format_bytes(delta.unsigned_abs()))
}

/// Formate un débit en octets/seconde.
pub fn format_rate(bytes_per_sec: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec))
}

/// Dessine une barre ASCII proportionnelle.
pub fn format_bar(ratio: f64, width: usize) -> String {
    let clamped = ratio.clamp(0.0, 1.0);
    let filled = (clamped * width as f64).round() as usize;
    let empty = width.saturating_sub(filled);
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_units() {
        assert_eq!(format_bytes(512), "512 o");
        assert_eq!(format_bytes(1024), "1.00 Kio");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.00 Mio");
        assert_eq!(format_signed_bytes(-2048), "-2.00 Kio");
        assert_eq!(format_rate(1024 * 1024), "1.00 Mio/s");
    }
}
