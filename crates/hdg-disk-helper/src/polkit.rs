//! Vérification d'autorisation Polkit (`org.freedesktop.PolicyKit1`).

use std::collections::HashMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use zbus::Variant;

pub const ACTION_CLEANUP: &str = "io.github.hdg-zero.disk.cleanup";
pub const ACTION_READ_ROOT: &str = "io.github.hdg-zero.disk.read-root";

#[derive(Debug, Clone, Serialize, Deserialize, zbus::zvariant::Type)]
struct PolkitSubject<'a> {
    kind: &'a str,
    details: HashMap<&'a str, Variant<'a>>,
}

#[derive(Debug, Clone, Deserialize, zbus::zvariant::Type)]
struct AuthResult {
    is_authorized: bool,
    is_challenge: bool,
    #[allow(dead_code)]
    details: HashMap<String, String>,
}

/// Vérifie auprès de Polkit que l'appelant D-Bus `sender` est autorisé pour `action_id`.
pub async fn check_polkit_authorization(
    conn: &zbus::Connection,
    sender: &str,
    action_id: &str,
) -> Result<bool> {
    let mut details: HashMap<&str, Variant<'_>> = HashMap::new();
    details.insert("name", Variant::from(sender));
    let subject = PolkitSubject {
        kind: "system-bus-name",
        details,
    };
    let empty_details: HashMap<&str, &str> = HashMap::new();

    let proxy = zbus::Proxy::new(
        conn,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )
    .await?;

    // Flag 1 = AllowUserInteraction
    let reply: AuthResult = proxy
        .call(
            "CheckAuthorization",
            &(subject, action_id, empty_details, 1u32, ""),
        )
        .await?;
    Ok(reply.is_authorized && !reply.is_challenge)
}
