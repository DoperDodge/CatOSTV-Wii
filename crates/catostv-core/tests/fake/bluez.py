# A stand-in for BlueZ, for testing `wii-pair` without Bluetooth (see
# ../wii_pair.rs).
#
#   bluez.py SCENARIO
#
# Takes the name org.bluez on the bus in DBUS_SYSTEM_BUS_ADDRESS, prints
# "ready", then one line for every call it gets.
import os
import sys

from gi.repository import Gio, GLib

SCENARIO = sys.argv[1]
ADAPTER = "/org/bluez/hci0"
# Another one, in the scenarios for it. Only this one hears the remote.
SECOND = "/org/bluez/hci1" if SCENARIO in ("second-adapter", "first-is-off", "first-fails") else None
REMOTE = (SECOND or ADAPTER) + "/dev_00_1F_32_AA_BB_CC"
SPEAKER = ADAPTER + "/dev_11_22_33_44_55_66"
JOYSTICK = ADAPTER + "/dev_66_55_44_33_22_11"
XML = """
<node>
  <interface name="org.freedesktop.DBus.ObjectManager">
    <method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
    <signal name="InterfacesAdded"><arg type="o"/><arg type="a{sa{sv}}"/></signal>
    <signal name="InterfacesRemoved"><arg type="o"/><arg type="as"/></signal>
  </interface>
  <interface name="org.bluez.Adapter1">
    <method name="SetDiscoveryFilter"><arg type="a{sv}" direction="in"/></method>
    <method name="StartDiscovery"/>
    <method name="StopDiscovery"/>
    <method name="RemoveDevice"><arg type="o" direction="in"/></method>
  </interface>
  <interface name="org.bluez.Device1">
    <method name="Pair"/>
    <method name="Connect"/>
    <property name="Trusted" type="b" access="readwrite"/>
  </interface>
</node>
"""
INFO = Gio.DBusNodeInfo.new_for_xml(XML)

address = os.environ["DBUS_SYSTEM_BUS_ADDRESS"]
bus = Gio.DBusConnection.new_for_address_sync(
    address,
    Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,
    None,
    None,
)
loop = GLib.MainLoop()
devices = {}
registered = {}
tries = {"Pair": 0, "Connect": 0}
searches = 0


def say(*words):
    print(*words, flush=True)


def variants(properties):
    kinds = {str: "s", bool: "b", int: "n"}
    return {
        k: GLib.Variant("u" if k == "Class" else kinds[type(v)], v) for k, v in properties.items()
    }


def emit(path, iface, signal, args):
    bus.emit_signal(None, path, iface, signal, args)


def add(path, **properties):
    devices[path] = properties
    if path not in registered:
        registered[path] = bus.register_object(
            path, INFO.lookup_interface("org.bluez.Device1"), on_device, None, on_set
        )
    emit(
        "/",
        "org.freedesktop.DBus.ObjectManager",
        "InterfacesAdded",
        GLib.Variant("(oa{sa{sv}})", (path, {"org.bluez.Device1": variants(properties)})),
    )


def change(path, **properties):
    devices[path].update(properties)
    emit(
        path,
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
        GLib.Variant("(sa{sv}as)", ("org.bluez.Device1", variants(properties), [])),
    )


def later(ms, do, *args, **kw):
    GLib.timeout_add(ms, lambda: do(*args, **kw) and False)


def again(path, **properties):
    if path in devices:
        change(path, **properties)
    else:
        add(path, **properties)


def discovery(adapter):
    """What the search turns up."""
    if adapter == ADAPTER:
        later(50, add, SPEAKER, Name="Speaker", RSSI=-40)
        if SECOND:
            return
    if SCENARIO == "known":
        # Paired long ago, and now in pairing mode. Once forgotten, only the
        # next search finds it.
        later(100, again, REMOTE, Class=0x002504, RSSI=-50)
    elif SCENARIO == "in-use":
        later(100, change, REMOTE, RSSI=-50)
    elif SCENARIO == "named":
        # Its kind is not known; the name comes when the search is over.
        later(100, add, REMOTE, Alias="00-1F-32-AA-BB-CC", RSSI=-50)
        later(200, change, REMOTE, Name="Nintendo RVL-CNT-01-TR", Alias="Nintendo RVL-CNT-01-TR")
    elif SCENARIO.startswith("joystick"):
        # Something else of the same kind answers first, and every time. Once
        # pairing it is called off BlueZ forgets to go on searching.
        later(100, again, JOYSTICK, Class=0x002504, RSSI=-30)
        if searches == (3 if SCENARIO == "joystick" else 2):
            later(200, add, REMOTE, Class=0x002504, RSSI=-50)
    elif SCENARIO == "away":
        # It answers the search but not the call, and is there again later.
        later(100, add, REMOTE, Class=0x002504, RSSI=-90)
        later(600, change, REMOTE, RSSI=-50)
    elif SCENARIO != "nobody" and (SCENARIO != "next-round" or searches == 2):
        # Old devices are found without a name. It comes with the connection.
        kind = 0x000508 if SCENARIO == "plus" else 0x002504
        later(100, add, REMOTE, Class=kind, Alias="00-1F-32-AA-BB-CC", RSSI=-50)


def on_root(_c, _s, _p, _i, method, _params, inv):
    objects = {}
    if SCENARIO != "no-adapter":
        on = SCENARIO not in ("off", "first-is-off")
        objects[ADAPTER] = {"org.bluez.Adapter1": variants({"Powered": on})}
    if SECOND:
        objects[SECOND] = {"org.bluez.Adapter1": variants({"Powered": True})}
    for path, properties in devices.items():
        objects[path] = {"org.bluez.Device1": variants(properties)}
    inv.return_value(GLib.Variant("(a{oa{sa{sv}}})", (objects,)))


def on_adapter(_c, _s, path, _i, method, params, inv):
    global searches
    args = params.unpack()
    where = ["on", "hci1"] if path == SECOND else []
    say(method, *[a if isinstance(a, str) else sorted(a.items()) for a in args], *where)
    if method == "StartDiscovery" and path == ADAPTER and SCENARIO in ("first-fails", "not-ready"):
        inv.return_dbus_error("org.bluez.Error.NotReady", "Resource Not Ready")
        return
    inv.return_value(None)
    if method == "StartDiscovery":
        searches += 1
        discovery(path)
    elif method == "RemoveDevice":
        devices.pop(args[0])
        emit(
            "/",
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesRemoved",
            GLib.Variant("(oas)", (args[0], ["org.bluez.Device1"])),
        )


NAMES = {REMOTE: "Nintendo RVL-CNT-01-TR" if SCENARIO == "plus" else "Nintendo RVL-CNT-01", JOYSTICK: "Joystick"}
FAILURES = {
    "joystick-refuses": {"Pair": 1},
    "away": {"Pair": 1},
    "pairs-late": {"Pair": 1},
    "refuses": {"Pair": 99},
    "connects-late": {"Connect": 2},
    "never-connects": {"Connect": 99},
}


def answer(inv, fails):
    if fails:
        inv.return_dbus_error("org.bluez.Error.AuthenticationFailed", "Authentication Failed")
    else:
        inv.return_value(None)


def on_device(_c, _s, path, _i, method, _params, inv):
    say(method, path.rsplit("/", 1)[1])
    tries[method] += 1
    fails = tries[method] <= FAILURES.get(SCENARIO, {}).get(method, 0)
    # The connection brings the name, if it comes about at all.
    if "Name" not in devices[path] and not (fails and SCENARIO == "away"):
        change(path, Name=NAMES[path])
    # (A joystick may wait for someone to confirm that it is the right one.)
    if (path, SCENARIO) not in ((JOYSTICK, "joystick"), (REMOTE, "hangs")):
        later(100, answer, inv, fails)


def on_set(_c, _s, path, _i, name, value):
    say("Set", name, value.unpack())
    return True


if SCENARIO in ("known", "in-use"):
    known = {"Name": "Nintendo RVL-CNT-01", "Paired": True, "Connected": SCENARIO == "in-use"}
    add(REMOTE, **known)
bus.register_object("/", INFO.lookup_interface("org.freedesktop.DBus.ObjectManager"), on_root, None, None)
for adapter in filter(None, (ADAPTER, SECOND)):
    bus.register_object(adapter, INFO.lookup_interface("org.bluez.Adapter1"), on_adapter, None, None)
if SCENARIO != "no-service":
    Gio.bus_own_name_on_connection(
        bus, "org.bluez", Gio.BusNameOwnerFlags.NONE, lambda *_: say("ready"), lambda *_: loop.quit()
    )
else:
    say("ready")
loop.run()
