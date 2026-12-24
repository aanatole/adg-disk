//! Client contre le faux service, sur une connexion directe : ni bus ni disque requis.

mod support;

use std::ops::ControlFlow;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use hdg_disk_volumes::{Client, DriveKind, HealthStatus, StorageState, VolumeContent, watch};
use zbus::connection::Builder;
use zeroize::Zeroizing;

struct Fixture {
    client: Client,
    mounts: tempfile::TempDir,
    _server: zbus::Connection,
}

impl Fixture {
    fn new() -> Self {
        let mounts = tempfile::tempdir().unwrap();
        let (ours, theirs) = UnixStream::pair().unwrap();
        let server = support::serve(
            Builder::unix_stream(theirs)
                .server(zbus::Guid::generate())
                .p2p(),
            mounts.path(),
        )
        .unwrap();
        let server = std::thread::spawn(move || zbus::block_on(server.build()).unwrap());
        let conn = zbus::block_on(Builder::unix_stream(ours).p2p().build()).unwrap();
        Self {
            client: Client::with_connection(conn),
            mounts,
            _server: server.join().unwrap(),
        }
    }

    fn state(&self) -> StorageState {
        self.client.state().unwrap()
    }
}

#[test]
fn state_groups_volumes_by_drive() {
    let fixture = Fixture::new();
    let state = fixture.state();

    let summary: Vec<_> = state
        .drives
        .iter()
        .map(|drive| (drive.kind, drive.volumes.len(), drive.can_eject()))
        .collect();
    assert_eq!(
        summary,
        [
            (DriveKind::Ssd, 1, false),
            (DriveKind::Nvme, 2, false),
            (DriveKind::Usb, 2, true),
        ]
    );
    assert_eq!(state.drives[2].name, "Kingston DataTraveler");
    assert_eq!(
        state.drives[2].device.as_deref(),
        Some(Path::new("/dev/sdb"))
    );

    // Le volume déverrouillé est dans son conteneur, pas à côté.
    let root = state.find_volume("/").unwrap();
    assert_eq!(root.device, Path::new("/dev/mapper/root"));
    assert!(root.is_critical());
    assert_eq!(root.mount_points().len(), 2);

    assert_eq!(state.other_volumes.len(), 1);
    assert_eq!(
        state.other_volumes[0].content,
        VolumeContent::Swap { active: true }
    );
}

#[test]
fn health_comes_from_nvme_attributes_or_ata_properties() {
    let state = Fixture::new().state();

    let ata = state.drives[0].health.as_ref().unwrap();
    assert_eq!(ata.status, HealthStatus::Warning);
    assert_eq!(ata.warnings, ["3 secteur(s) défectueux"]);
    assert_eq!(ata.power_on_hours, Some(21_400));
    assert_eq!(ata.temperature_celsius.map(f64::round), Some(35.0));
    assert_eq!(ata.wear_percent, None);

    let nvme = state.drives[1].health.as_ref().unwrap();
    assert_eq!(nvme.status, HealthStatus::Good);
    assert_eq!(nvme.wear_percent, Some(4));
    assert_eq!(nvme.power_on_hours, Some(5_230));

    assert_eq!(state.drives[2].health, None);
}

#[test]
fn mount_then_unmount() {
    let fixture = Fixture::new();
    let state = fixture.state();
    let photos = state.find_volume("PHOTOS").unwrap();

    let path = fixture.client.mount(photos, false).unwrap();
    assert_eq!(path, fixture.mounts.path().join("PHOTOS"));

    let state = fixture.state();
    let photos = state.find_volume(path.to_str().unwrap()).unwrap();
    assert!(matches!(
        photos.content,
        VolumeContent::Filesystem { usage: Some(_), .. }
    ));
    let err = fixture.client.mount(photos, false).unwrap_err();
    assert!(err.to_string().contains("déjà monté"));

    fixture.client.unmount(photos).unwrap();
    assert!(
        fixture
            .state()
            .find_volume("PHOTOS")
            .unwrap()
            .mount_points()
            .is_empty()
    );
}

#[test]
fn system_volumes_cannot_be_released() {
    let fixture = Fixture::new();
    let state = fixture.state();

    for volume in ["/", "/dev/nvme0n1p1"] {
        let err = fixture
            .client
            .unmount(state.find_volume(volume).unwrap())
            .unwrap_err();
        assert!(err.to_string().contains("utilisé par le système"), "{err}");
    }
    let container = state.find_volume("/dev/nvme0n1p2").unwrap();
    assert!(fixture.client.lock(container).is_err());
    assert!(fixture.client.eject(&state.drives[1]).is_err());
}

#[test]
fn busy_volume_reports_who_uses_it() {
    let fixture = Fixture::new();
    let photos = fixture.state().find_volume("PHOTOS").unwrap().clone();
    let path = fixture.client.mount(&photos, false).unwrap();
    // Ce fichier fait échouer le faux démontage, et ce test le tient ouvert.
    let held = std::fs::File::create(path.join("occupe")).unwrap();

    let photos = fixture.state().find_volume("PHOTOS").unwrap().clone();
    let err = format!("{:#}", fixture.client.unmount(&photos).unwrap_err());
    assert!(err.contains(&format!("({})", std::process::id())), "{err}");

    drop(held);
    std::fs::remove_file(path.join("occupe")).unwrap();
    fixture.client.unmount(&photos).unwrap();
}

#[test]
fn unlock_mounts_the_content_and_eject_releases_everything() {
    let fixture = Fixture::new();
    let state = fixture.state();
    let container = state.find_volume("/dev/sdb2").unwrap();

    let wrong = Zeroizing::new("mauvaise".to_string());
    let err = format!("{:#}", fixture.client.unlock(container, wrong).unwrap_err());
    assert!(err.ends_with("phrase secrète incorrecte"), "{err}");

    let right = Zeroizing::new(support::PASSPHRASE.to_string());
    let path = fixture.client.unlock(container, right).unwrap();
    assert_eq!(path, Some(fixture.mounts.path().join("Coffre")));

    let state = fixture.state();
    fixture
        .client
        .mount(state.find_volume("PHOTOS").unwrap(), true)
        .unwrap();

    let state = fixture.state();
    let usb = state.find_drive("/dev/sdb").unwrap();
    assert_eq!(
        state
            .volumes()
            .filter(|v| v.label.as_deref() == Some("Coffre"))
            .count(),
        1
    );
    fixture.client.eject(usb).unwrap();
    let state = fixture.state();
    assert_eq!(state.drives.len(), 2);
    assert!(state.find_volume("/dev/sdb1").is_err());
}

#[test]
fn errors_are_translated() {
    let fixture = Fixture::new();
    let state = fixture.state();
    let err = format!(
        "{:#}",
        fixture.client.refresh_health(&state.drives[0]).unwrap_err()
    );
    assert!(err.ends_with("authentification annulée"), "{err}");
}

#[test]
fn watch_reports_each_change_once_settled() {
    let fixture = Fixture::new();
    let photos = fixture.state().find_volume("PHOTOS").unwrap().clone();
    let (tx, rx) = mpsc::channel();

    std::thread::scope(|scope| {
        scope.spawn(|| {
            watch(&fixture.client, |state| {
                let state = state.unwrap();
                let mounted = !state
                    .find_volume("PHOTOS")
                    .unwrap()
                    .mount_points()
                    .is_empty();
                tx.send(mounted).unwrap();
                if mounted {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            })
            .unwrap();
        });
        assert!(!rx.recv_timeout(Duration::from_secs(5)).unwrap());
        fixture.client.mount(&photos, false).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
    });
}
