use std::collections::HashMap;
use std::path::PathBuf;

use adg_disk_volumes::{
    Client, DriveKind, HealthStatus, VolumeContent, build_storage_state, parse_apfs_list,
    parse_diskutil_info, parse_diskutil_list, parse_smartctl_json,
};
use zeroize::Zeroizing;

const SAMPLE_LIST_PLIST: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>WholeDisks</key>
    <array><string>disk0</string><string>disk3</string></array>
    <key>AllDisksAndPartitions</key>
    <array>
        <dict>
            <key>DeviceIdentifier</key><string>disk0</string>
            <key>Partitions</key>
            <array>
                <dict><key>DeviceIdentifier</key><string>disk0s1</string></dict>
                <dict><key>DeviceIdentifier</key><string>disk0s2</string></dict>
            </array>
        </dict>
        <dict>
            <key>DeviceIdentifier</key><string>disk3</string>
            <key>APFSVolumes</key>
            <array>
                <dict><key>DeviceIdentifier</key><string>disk3s1s1</string></dict>
                <dict><key>DeviceIdentifier</key><string>disk3s5</string></dict>
            </array>
        </dict>
    </array>
</dict>
</plist>"#;

const SAMPLE_APFS_PLIST: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Containers</key>
    <array>
        <dict>
            <key>ContainerReference</key><string>disk3</string>
            <key>PhysicalStores</key>
            <array><dict><key>DeviceIdentifier</key><string>disk0s2</string></dict></array>
        </dict>
    </array>
</dict>
</plist>"#;

fn info_plist(id: &str, name: &str, size: u64, extra: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>DeviceIdentifier</key><string>{id}</string>
    <key>DeviceNode</key><string>/dev/{id}</string>
    <key>MediaName</key><string>{name}</string>
    <key>TotalSize</key><integer>{size}</integer>
    {extra}
</dict>
</plist>"#
    )
    .into_bytes()
}

#[test]
fn builds_apfs_storage_state_from_diskutil_plists_and_smartctl() {
    let list = parse_diskutil_list(SAMPLE_LIST_PLIST).unwrap();
    let apfs = parse_apfs_list(SAMPLE_APFS_PLIST).unwrap();

    let mut infos = HashMap::new();
    infos.insert(
        "disk0".into(),
        parse_diskutil_info(&info_plist(
            "disk0",
            "APPLE SSD AP1024Z",
            1_000_000_000_000,
            "<key>Internal</key><true/><key>SolidState</key><true/><key>BusProtocol</key><string>NVMe</string><key>SMARTStatus</key><string>Verified</string>",
        ))
        .unwrap(),
    );
    infos.insert(
        "disk0s1".into(),
        parse_diskutil_info(&info_plist(
            "disk0s1",
            "EFI",
            524_288_000,
            "<key>ParentWholeDisk</key><string>disk0</string><key>FilesystemType</key><string>msdos</string>",
        ))
        .unwrap(),
    );
    infos.insert(
        "disk0s2".into(),
        parse_diskutil_info(&info_plist(
            "disk0s2",
            "Container",
            999_000_000_000,
            "<key>ParentWholeDisk</key><string>disk0</string><key>Content</key><string>Apple_APFS</string>",
        ))
        .unwrap(),
    );
    infos.insert(
        "disk3s1s1".into(),
        parse_diskutil_info(&info_plist(
            "disk3s1s1",
            "Macintosh HD",
            999_000_000_000,
            "<key>VolumeName</key><string>Macintosh HD</string><key>FilesystemType</key><string>apfs</string><key>MountPoint</key><string>/</string><key>Internal</key><true/>",
        ))
        .unwrap(),
    );
    infos.insert(
        "disk3s5".into(),
        parse_diskutil_info(&info_plist(
            "disk3s5",
            "Data",
            999_000_000_000,
            "<key>VolumeName</key><string>Data</string><key>FilesystemType</key><string>apfs</string><key>MountPoint</key><string>/System/Volumes/Data</string><key>Encryption</key><true/><key>Locked</key><false/><key>Internal</key><true/>",
        ))
        .unwrap(),
    );

    let nvme_json = r#"{
        "smart_status": { "passed": true },
        "temperature": { "current": 39 },
        "power_on_time": { "hours": 900 },
        "power_cycle_count": 120,
        "nvme_smart_health_information_log": {
            "percentage_used": 5,
            "available_spare": 100,
            "media_errors": 0,
            "data_units_written": 20000
        }
    }"#;
    let mut smart = HashMap::new();
    smart.insert("disk0".into(), parse_smartctl_json(nvme_json).unwrap());

    let state = build_storage_state(&list, &apfs, &infos, &smart);
    assert_eq!(state.drives.len(), 1);
    let drive = &state.drives[0];
    assert_eq!(drive.kind, DriveKind::Nvme);
    assert_eq!(
        drive.health.as_ref().unwrap().temperature_celsius,
        Some(39.0)
    );
    assert_eq!(drive.health.as_ref().unwrap().status, HealthStatus::Good);
    assert_eq!(
        drive.health.as_ref().unwrap().bytes_written,
        Some(10_240_000_000)
    );
    assert!(drive.is_critical());
    assert!(state.find_volume("Macintosh HD").unwrap().is_critical());
    assert!(matches!(
        state.find_volume("Data").unwrap().content,
        VolumeContent::Encrypted { unlocked: Some(_) }
    ));
}

#[test]
fn parses_failing_ata_smartctl_json() {
    let ata_json = r#"{
        "smart_status": { "passed": false },
        "temperature": { "current": 54 },
        "ata_smart_attributes": {
            "table": [
                { "id": 5, "raw": { "value": 12 } },
                { "id": 197, "raw": { "value": 3 } }
            ]
        }
    }"#;
    let health = parse_smartctl_json(ata_json).unwrap();
    assert_eq!(health.status, HealthStatus::Failing);
    assert_eq!(health.bad_sectors, Some(15));
    assert_eq!(health.temperature_celsius, Some(54.0));
}

#[test]
fn demo_mode_supports_unlock_unmount_mount_and_protects_system() {
    unsafe {
        std::env::set_var("ADG_DISK_DEMO_VOLUMES", "1");
    }
    let client = Client::connect().unwrap();
    let state = client.state().unwrap();
    assert_eq!(state.drives.len(), 3);

    let root_vol = state.find_volume("Macintosh HD").unwrap();
    assert!(client.unmount(root_vol).is_err());

    let locked = state.find_volume("ARCHIVES").unwrap();
    let mp = client
        .unlock(locked, Zeroizing::new("secret".into()))
        .unwrap();
    assert_eq!(mp, Some(PathBuf::from("/Volumes/ARCHIVES")));

    let unlocked = client.state().unwrap();
    let archives = unlocked.find_volume("ARCHIVES").unwrap();
    client.lock(archives).unwrap();

    let photos = client.state().unwrap();
    let usb = photos.find_volume("PHOTOS").unwrap();
    client.unmount(usb).unwrap();
    let remounted = client.mount(usb, true).unwrap();
    assert_eq!(remounted, PathBuf::from("/Volumes/PHOTOS"));
}
