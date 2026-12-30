//! TVs with several Bluetooth adapters, such as a USB stick beside the one
//! that is built in.
//!
//! `bluetoothctl` only works with one of them, the one BlueZ got to know
//! last, and that can be another one after a restart. BlueZ itself runs them
//! all: a device of another adapter connects as ever, but it would be missing
//! from every list and could be neither disconnected nor forgotten. So with
//! several adapters BlueZ is asked directly, with systemd's `busctl`. With
//! one adapter nothing here is used.

use super::{BluetoothStatus, Device, DeviceInfo};
use crate::mpv::{Json, parse_json};
use crate::process::{Cmd, Runner};
use std::path::Path;

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";

/// How many adapters `/sys/class/bluetooth` has. (`hci0` is one, `hci0:42` a
/// connection.)
pub(super) fn count(class: &Path) -> usize {
    let is_adapter = |name: &str| {
        name.strip_prefix("hci")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    std::fs::read_dir(class).map_or(0, |dir| {
        dir.flatten()
            .filter(|e| e.file_name().to_str().is_some_and(is_adapter))
            .count()
    })
}

/// Everything BlueZ knows.
#[derive(Debug, Default)]
pub(super) struct Objects {
    /// D-Bus path, and whether it is on.
    adapters: Vec<(String, bool)>,
    /// D-Bus path and details. A device that several adapters know is here
    /// once for each.
    devices: Vec<(String, DeviceInfo)>,
}

impl Objects {
    pub fn read(r: &mut dyn Runner) -> Option<Self> {
        let out = r
            .run(&Cmd::new("busctl").args([
                "--json=short",
                "call",
                BLUEZ,
                "/",
                "org.freedesktop.DBus.ObjectManager",
                "GetManagedObjects",
            ]))
            .ok()?;
        out.success().then(|| Self::parse(&out.stdout)).flatten()
    }

    fn parse(text: &str) -> Option<Self> {
        let json = parse_json(text)?;
        let Json::Obj(objects) = json.get("data")?.as_arr()?.first()? else {
            return None;
        };
        let mut all = Self::default();
        for (path, interfaces) in objects {
            // It ends up in a shell command (`is_connected`).
            if !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_".contains(&b))
            {
                continue;
            }
            // Every property is {"type": …, "data": …}.
            let get = |interface: &str, key: &str| interfaces.get(interface)?.get(key)?.get("data");
            let text = |key| get(DEVICE, key).and_then(Json::as_str).map(str::to_string);
            let yes = |i, key| get(i, key).and_then(Json::as_bool).unwrap_or(false);
            if interfaces.get(ADAPTER).is_some() {
                all.adapters.push((path.clone(), yes(ADAPTER, "Powered")));
            } else if let Some(address) = text("Address").filter(|a| super::is_valid_mac(a)) {
                let services = get(DEVICE, "UUIDs").and_then(Json::as_arr).unwrap_or(&[]);
                let hid = services
                    .iter()
                    .filter_map(Json::as_str)
                    .any(|u| u.starts_with("00001812-") || u.starts_with("00001124-"));
                all.devices.push((
                    path.clone(),
                    DeviceInfo {
                        name: text("Alias")
                            .or_else(|| text("Name"))
                            .filter(|n| !n.is_empty())
                            .unwrap_or_else(|| address.clone()),
                        address: address.to_ascii_uppercase(),
                        paired: yes(DEVICE, "Paired"),
                        trusted: yes(DEVICE, "Trusted"),
                        connected: yes(DEVICE, "Connected"),
                        icon: text("Icon"),
                        battery: get("org.bluez.Battery1", "Percentage")
                            .and_then(Json::as_f64)
                            .filter(|p| (0.0..=100.0).contains(p))
                            .map(|p| p as u8),
                        hid,
                    },
                ));
            }
        }
        Some(all)
    }

    pub fn status(&self) -> BluetoothStatus {
        BluetoothStatus {
            available: !self.adapters.is_empty(),
            powered: self.adapters.iter().any(|(_, on)| *on),
        }
    }

    pub fn paired(&self) -> Vec<Device> {
        self.list(&[|d| d.paired])
    }

    /// See [`super::known_devices`].
    pub fn known(&self) -> Vec<Device> {
        self.list(&[|d| d.paired, |d| d.trusted])
    }

    /// Those of the first kind, then those of the next, each device once.
    fn list(&self, kinds: &[fn(&DeviceInfo) -> bool]) -> Vec<Device> {
        let mut list: Vec<Device> = Vec::new();
        for is_one in kinds {
            for (_, d) in self.devices.iter().filter(|(_, d)| is_one(d)) {
                if !list.iter().any(|known| known.address == d.address) {
                    list.push(Device {
                        address: d.address.clone(),
                        name: d.name.clone(),
                    });
                }
            }
        }
        list
    }

    /// The device, at the adapter it is connected to or else paired with.
    pub fn find(&self, mac: &str) -> Option<&(String, DeviceInfo)> {
        self.of(mac)
            .max_by_key(|(_, d)| (d.connected, d.paired, d.trusted))
    }

    fn of(&self, mac: &str) -> impl Iterator<Item = &(String, DeviceInfo)> {
        self.devices
            .iter()
            .filter(move |(_, d)| d.address.eq_ignore_ascii_case(mac))
    }

    /// The commands that switch all of them on or off.
    pub fn set_power(&self, on: bool) -> Vec<Cmd> {
        let to = if on { "true" } else { "false" };
        self.adapters
            .iter()
            .filter(|(_, is)| *is != on)
            .map(|(path, _)| {
                Cmd::new("busctl").args(["set-property", BLUEZ, path, ADAPTER, "Powered", "b", to])
            })
            .collect()
    }

    /// The commands that disconnect it, wherever it is connected.
    pub fn disconnect(&self, mac: &str) -> Vec<Cmd> {
        self.of(mac)
            .filter(|(_, d)| d.connected)
            .map(|(path, _)| Cmd::new("busctl").args(["call", BLUEZ, path, DEVICE, "Disconnect"]))
            .collect()
    }

    /// The commands that make every adapter forget it.
    pub fn remove(&self, mac: &str) -> Vec<Cmd> {
        self.of(mac)
            .filter_map(|(path, _)| {
                let (adapter, _) = path.rsplit_once('/')?;
                Some(Cmd::new("busctl").args([
                    "call",
                    BLUEZ,
                    adapter,
                    ADAPTER,
                    "RemoveDevice",
                    "o",
                    path,
                ]))
            })
            .collect()
    }
}

/// Connect the device at `path`.
pub(super) fn connect(path: &str) -> Cmd {
    Cmd::new("busctl").args(["call", BLUEZ, path, DEVICE, "Connect"])
}

/// A shell command that succeeds while the device at `path` is connected.
pub(super) fn is_connected(path: &str) -> String {
    format!("busctl get-property {BLUEZ} {path} {DEVICE} Connected | grep -q true")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::process::{Output, fake::FakeRunner};

    /// What BlueZ 5.88 says with two adapters (shortened): the remote is
    /// paired with the first and connected, the second has only heard of it.
    /// Headphones are paired with the second, and a pad's pairing is void.
    pub const OBJECTS: &str = r#"{"type":"a{oa{sa{sv}}}","data":[{"/org/bluez":{"org.freedesktop.DBus.Introspectable":{},"org.bluez.AgentManager1":{}},"/org/bluez/hci1":{"org.bluez.Adapter1":{"Address":{"type":"s","data":"00:1A:7D:00:71:14"},"Name":{"type":"s","data":"catostv #2"},"Class":{"type":"u","data":7077888},"Powered":{"type":"b","data":false},"UUIDs":{"type":"as","data":["0000111e-0000-1000-8000-00805f9b34fb"]}},"org.freedesktop.DBus.Properties":{}},"/org/bluez/hci0":{"org.bluez.Adapter1":{"Address":{"type":"s","data":"00:1A:7D:00:71:13"},"Powered":{"type":"b","data":true}}},"/org/bluez/hci1/dev_00_1F_32_AA_BB_CC":{"org.bluez.Device1":{"Address":{"type":"s","data":"00:1F:32:AA:BB:CC"},"Alias":{"type":"s","data":"00-1F-32-AA-BB-CC"},"Paired":{"type":"b","data":false},"Trusted":{"type":"b","data":false},"Connected":{"type":"b","data":false}}},"/org/bluez/hci0/dev_00_1F_32_AA_BB_CC":{"org.bluez.Device1":{"Address":{"type":"s","data":"00:1F:32:AA:BB:CC"},"Name":{"type":"s","data":"Nintendo RVL-CNT-01"},"Alias":{"type":"s","data":"Nintendo RVL-CNT-01"},"Icon":{"type":"s","data":"input-gaming"},"Paired":{"type":"b","data":true},"Bonded":{"type":"b","data":true},"Trusted":{"type":"b","data":true},"Connected":{"type":"b","data":true},"UUIDs":{"type":"as","data":["00001124-0000-1000-8000-00805f9b34fb","00001200-0000-1000-8000-00805f9b34fb"]},"Adapter":{"type":"o","data":"/org/bluez/hci0"}},"org.bluez.Input1":{"ReconnectMode":{"type":"s","data":"device"}}},"/org/bluez/hci0/dev_E4_17_D8_AA_BB_CC":{"org.bluez.Device1":{"Address":{"type":"s","data":"E4:17:D8:AA:BB:CC"},"Alias":{"type":"s","data":"8BitDo SN30 Pro"},"Paired":{"type":"b","data":false},"Trusted":{"type":"b","data":true},"Connected":{"type":"b","data":false}}},"/org/bluez/hci1/dev_2C_BE_EE_3A_D7_46":{"org.bluez.Device1":{"Address":{"type":"s","data":"2C:BE:EE:3A:D7:46"},"Alias":{"type":"s","data":"CMF Buds 2a"},"Icon":{"type":"s","data":"audio-headset"},"Paired":{"type":"b","data":true},"Trusted":{"type":"b","data":true},"Connected":{"type":"b","data":false},"UUIDs":{"type":"as","data":["0000110b-0000-1000-8000-00805f9b34fb"]}},"org.bluez.Battery1":{"Percentage":{"type":"y","data":80}}}}]}"#;

    const REMOTE: &str = "00:1F:32:AA:BB:CC";

    fn objects() -> Objects {
        Objects::parse(OBJECTS).unwrap()
    }

    fn lines(cmds: &[Cmd]) -> Vec<String> {
        cmds.iter().map(Cmd::display).collect()
    }

    #[test]
    fn counts_adapters_and_not_connections() {
        let dir = crate::testutil::TempDir::new("hci");
        assert_eq!(count(&dir.path().join("missing")), 0);
        for name in ["hci0", "hci0:42", "hci0:11", "hci1", "hci", "rfkill"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        assert_eq!(count(dir.path()), 2);
    }

    #[test]
    fn lists_the_devices_of_every_adapter_once() {
        let names: Vec<_> = objects().known().into_iter().map(|d| d.name).collect();
        assert_eq!(
            names,
            ["Nintendo RVL-CNT-01", "CMF Buds 2a", "8BitDo SN30 Pro"],
            "the void pairing comes last"
        );
        assert_eq!(objects().paired().len(), 2);
    }

    #[test]
    fn finds_a_device_where_it_is_paired() {
        let all = objects();
        let (path, info) = all.find(&REMOTE.to_lowercase()).unwrap();
        assert_eq!(path, "/org/bluez/hci0/dev_00_1F_32_AA_BB_CC");
        assert_eq!(
            *info,
            DeviceInfo {
                address: REMOTE.into(),
                name: "Nintendo RVL-CNT-01".into(),
                paired: true,
                trusted: true,
                connected: true,
                icon: Some("input-gaming".into()),
                battery: None,
                hid: true,
            }
        );
        let (_, buds) = all.find("2C:BE:EE:3A:D7:46").unwrap();
        assert_eq!((buds.battery, buds.hid), (Some(80), false));
        assert!(all.find("11:22:33:44:55:66").is_none());
    }

    #[test]
    fn is_on_when_one_adapter_is() {
        let all = objects();
        let on = |s: BluetoothStatus| (s.available, s.powered);
        assert_eq!(on(all.status()), (true, true));
        assert_eq!(on(Objects::default().status()), (false, false));
        // Those that are not yet as they should be.
        assert_eq!(
            lines(&all.set_power(false)),
            ["busctl set-property org.bluez /org/bluez/hci0 org.bluez.Adapter1 Powered b false"]
        );
        assert_eq!(
            lines(&all.set_power(true)),
            ["busctl set-property org.bluez /org/bluez/hci1 org.bluez.Adapter1 Powered b true"]
        );
    }

    #[test]
    fn disconnects_and_forgets_at_the_right_adapter() {
        let all = objects();
        assert_eq!(
            lines(&all.disconnect(REMOTE)),
            [
                "busctl call org.bluez /org/bluez/hci0/dev_00_1F_32_AA_BB_CC org.bluez.Device1 Disconnect"
            ]
        );
        assert_eq!(
            lines(&all.remove(REMOTE)),
            [
                "busctl call org.bluez /org/bluez/hci1 org.bluez.Adapter1 RemoveDevice o /org/bluez/hci1/dev_00_1F_32_AA_BB_CC",
                "busctl call org.bluez /org/bluez/hci0 org.bluez.Adapter1 RemoveDevice o /org/bluez/hci0/dev_00_1F_32_AA_BB_CC",
            ]
        );
        assert!(all.disconnect("11:22:33:44:55:66").is_empty());
    }

    #[test]
    fn an_answer_it_cannot_read_counts_as_none() {
        for text in ["", "{}", "not json", r#"{"type":"s","data":["x"]}"#] {
            assert!(Objects::parse(text).is_none(), "{text}");
        }
        let mut r = FakeRunner::new();
        r.push(Output {
            code: Some(1),
            stderr: "Failed to connect to bus".into(),
            ..Output::ok(OBJECTS)
        });
        r.push(Output::ok(OBJECTS));
        assert!(Objects::read(&mut r).is_none());
        assert!(Objects::read(&mut r).is_some());
    }
}
