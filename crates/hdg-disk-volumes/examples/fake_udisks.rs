//! Publie le faux UDisks2 des tests sur un bus privé, pour essayer hdg-disk sans toucher un disque.
//! Mode d'emploi : `scripts/demo-volumes.sh`.

#[path = "../tests/support/mod.rs"]
mod support;

use std::path::PathBuf;

fn main() -> zbus::Result<()> {
    let mounts = std::env::args_os()
        .nth(1)
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let builder = zbus::connection::Builder::system().name("org.freedesktop.UDisks2");
    let _conn = zbus::block_on(support::serve(builder, &mounts)?.build())?;
    println!(
        "Faux UDisks2 prêt, phrase secrète : {}",
        support::PASSPHRASE
    );
    loop {
        std::thread::park();
    }
}
