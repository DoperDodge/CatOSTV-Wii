# A stand-in for BlueZ with one adapter, for testing `wii-pair` without
# Bluetooth (see ../wii_pair.rs).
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
REMOTE = ADAPTER + "/dev_00_1F_32_AA_BB_CC"
SPEAKER = ADAPTER + "/dev_11_22_33_44_55_66"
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


def say(*words):
    print(*words, flush=True)


def variants(properties):
    kinds = {str: "s", bool: "b", int: "n"}
    return {k: GLib.Variant(kinds[type(v)], v) for k, v in properties.items()}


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


def discovery():
    """What the search turns up."""
    later(50, add, SPEAKER, Name="Speaker", RSSI=-40)
    if SCENARIO == "known":
        # Paired long ago, and now in pairing mode.
        later(100, change, REMOTE, RSSI=-50)
    elif SCENARIO == "in-use":
        later(100, change, REMOTE, RSSI=-50)
    elif SCENARIO != "nobody":
        # Old devices are found first and tell their name later.
        later(100, add, REMOTE, Alias="00-1F-32-AA-BB-CC", RSSI=-50)
        later(200, change, REMOTE, Name="Nintendo RVL-CNT-01-TR", Alias="Nintendo RVL-CNT-01-TR")


def on_root(_c, _s, _p, _i, method, _params, inv):
    objects = {}
    if SCENARIO != "no-adapter":
        objects[ADAPTER] = {"org.bluez.Adapter1": variants({"Powered": SCENARIO != "off"})}
    for path, properties in devices.items():
        objects[path] = {"org.bluez.Device1": variants(properties)}
    inv.return_value(GLib.Variant("(a{oa{sa{sv}}})", (objects,)))


def on_adapter(_c, _s, _p, _i, method, params, inv):
    args = params.unpack()
    say(method, *[a if isinstance(a, str) else sorted(a.items()) for a in args])
    inv.return_value(None)
    if method == "StartDiscovery":
        discovery()
    elif method == "RemoveDevice":
        devices.pop(args[0])
        emit(
            "/",
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesRemoved",
            GLib.Variant("(oas)", (args[0], ["org.bluez.Device1"])),
        )
        # The search is still running and finds it again.
        later(100, add, args[0], Name="Nintendo RVL-CNT-01", RSSI=-50)


FAILURES = {
    "pairs-late": {"Pair": 1},
    "refuses": {"Pair": 99},
    "connects-late": {"Connect": 2},
    "never-connects": {"Connect": 99},
}


def on_device(_c, _s, path, _i, method, _params, inv):
    say(method, path.rsplit("/", 1)[1])
    tries[method] += 1
    if tries[method] <= FAILURES.get(SCENARIO, {}).get(method, 0):
        inv.return_dbus_error("org.bluez.Error.AuthenticationFailed", "Authentication Failed")
    else:
        inv.return_value(None)


def on_set(_c, _s, path, _i, name, value):
    say("Set", name, value.unpack())
    return True


if SCENARIO in ("known", "in-use"):
    known = {"Name": "Nintendo RVL-CNT-01", "Paired": True, "Connected": SCENARIO == "in-use"}
    add(REMOTE, **known)
bus.register_object("/", INFO.lookup_interface("org.freedesktop.DBus.ObjectManager"), on_root, None, None)
bus.register_object(ADAPTER, INFO.lookup_interface("org.bluez.Adapter1"), on_adapter, None, None)
if SCENARIO != "no-service":
    Gio.bus_own_name_on_connection(
        bus, "org.bluez", Gio.BusNameOwnerFlags.NONE, lambda *_: say("ready"), lambda *_: loop.quit()
    )
else:
    say("ready")
loop.run()
