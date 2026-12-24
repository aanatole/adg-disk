//! Parseur JSON `smartctl -j -a` (NVMe et ATA/SATA).

use crate::model::{Health, HealthStatus};

/// Parse la sortie JSON de `smartctl -j -a <device>` en `Health`.
pub fn parse_smartctl_json(json_str: &str) -> Option<Health> {
    let val: serde_json::Value = serde_json::from_str(json_str).ok()?;
    let now = val
        .pointer("/local_time/time_t")
        .and_then(|v| v.as_u64())
        .unwrap_or_else(jiff_now_secs);
    let mut health = Health::new(now);

    let passed = val
        .pointer("/smart_status/passed")
        .and_then(|v| v.as_bool());
    if passed == Some(false) {
        health.flag(
            HealthStatus::Failing,
            "le disque signale une panne SMART prochaine",
        );
    }

    health.temperature_celsius = val.pointer("/temperature/current").and_then(|v| v.as_f64());
    health.power_on_hours = val.pointer("/power_on_time/hours").and_then(|v| v.as_u64());
    health.power_cycles = val.pointer("/power_cycle_count").and_then(|v| v.as_u64());

    if let Some(nvme) = val.get("nvme_smart_health_information_log") {
        health.wear_percent = nvme.get("percentage_used").and_then(|v| v.as_u64());
        health.spare_percent = nvme.get("available_spare").and_then(|v| v.as_u64());
        health.unsafe_shutdowns = nvme.get("unsafe_shutdowns").and_then(|v| v.as_u64());
        health.media_errors = nvme.get("media_errors").and_then(|v| v.as_u64());
        // NVMe data_units_written est exprimé en unités de 512 000 octets (1000 × 512).
        health.bytes_written = nvme
            .get("data_units_written")
            .and_then(|v| v.as_u64())
            .map(|u| u.saturating_mul(512_000));
        if let Some(crit) = nvme.get("critical_warning").and_then(|v| v.as_u64())
            && crit != 0
        {
            health.flag(
                HealthStatus::Failing,
                format!("avertissement critique NVMe (0x{crit:x})"),
            );
        }
        if let Some(wear @ 100..) = health.wear_percent {
            health.flag(
                HealthStatus::Warning,
                format!("durée de vie SSD estimée atteinte ({wear} %)"),
            );
        }
        if let Some(errs @ 1..) = health.media_errors {
            health.flag(
                HealthStatus::Warning,
                format!("{errs} erreur(s) d'intégrité NVMe"),
            );
        }
    }

    if let Some(attrs) = val
        .pointer("/ata_smart_attributes/table")
        .and_then(|v| v.as_array())
    {
        for attr in attrs {
            let id = attr.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            let raw = attr
                .pointer("/raw/value")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            // Attribut 5 : Reallocated_Sector_Ct, 197 : Current_Pending_Sector.
            if id == 5 || id == 197 {
                health.bad_sectors = Some(health.bad_sectors.unwrap_or(0).saturating_add(raw));
            }
        }
        if let Some(bad @ 1..) = health.bad_sectors {
            health.flag(
                HealthStatus::Warning,
                format!("{bad} secteur(s) défectueux ou en attente"),
            );
        }
    }

    Some(health)
}

fn jiff_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
