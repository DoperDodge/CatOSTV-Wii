# CatosTV Wii Remote, Universal Input, and Streaming Compatibility Plan

**Execution target:** Claude Opus 5.6, Extra High reasoning, in Grok Build  
**Project:** A user-maintained fork of CatosTV / CatOSTV  
**Upstream reference:** https://github.com/CatosTV/CatOSTV  
**Status:** Implementation plan. Confirm the actual fork, branch, and commit before making code changes.

---

## 1. Mission

Extend the CatosTV fork into a polished living-room system that:

1. Pairs and configures a Nintendo Wii Remote from a dedicated area beneath Bluetooth settings, including button remapping, pointer sensitivity, and IR calibration.
2. Provides a verified, maintainable path for the streaming services discussed in the CatosTV conversation: Netflix, Crunchyroll, YouTube, Hulu, Disney+, Amazon Prime Video, and Twitch, with room for more providers.
3. Makes Wii Remote buttons and pointing available at the operating-system session level so they work across CatosTV, Linux applications, browsers, Android TV apps, and supported full-screen applications.

The target is an integrated TV experience, not a launcher-only demo. Keep CatosTV’s existing visual language, navigation conventions, app launch behavior, and safety features. The Wii Remote pointer must look exactly like the classic pointer hand shown in the Nintendo Wii system interface. Do not substitute CatosTV’s current hand or a standard mouse arrow if it looks different. Reuse CatosTV’s cursor rendering and system input path where possible, but provide a Wii-specific cursor visual that matches the Wii reference in silhouette, proportions, orientation, color, edge treatment, hotspot, size, and pointer states.

## 2. Source and branch assumptions

The earlier conversation identified the public upstream as CatosTV/CatOSTV. The actual working fork URL was not supplied in chat. Before implementation:

- Inspect the checkout’s remotes, branch, commit, uncommitted changes, and repository instructions.
- Confirm that the fork is based on CatosTV/CatOSTV or document the actual base if it has diverged.
- Do not overwrite or reformat unrelated user changes.
- Read the current README, MANUAL, ANDROID guide, build scripts, input settings, Bluetooth and session-daemon code, Android integration, and tests in the actual checkout. Paths in upstream may have moved.
- Establish a clean baseline build and record the exact command and result before modifying code.
- Treat the current upstream documentation as a starting point, not proof that the fork has the same code or capabilities.

The upstream project is a Rust and egui-based x86-64 TV distribution. Its documented app stack includes CatTube, Catfyn, Android TV apps, Linux apps, Bluetooth remotes, controllers, HDMI-CEC, and a session input daemon. The current upstream Android guide specifically describes a Widevine L3 limitation that can prevent Netflix, Prime Video, and Disney+ from playing or can reduce quality. Verify whether that limitation and the Android image still apply to the target fork before planning implementation details.

## 3. Product outcomes and definitions

### 3.1 Wii Remote support

A user can open Settings → Bluetooth → Wii Remote, connect a remote without a terminal, calibrate its pointer, change sensitivity, remap buttons, and use the result across the supported CatosTV session.

“Full Wii Remote capability” means handling the standard remote buttons and IR pointer, plus accelerometer, rumble, LEDs, battery state, and supported extensions where the Linux driver stack exposes them. Support each remote revision and extension only after verifying it on real hardware. State unsupported extensions clearly in the UI and manual.

A Wii sensor bar is a powered pair of infrared light sources. The Wii Remote contains the IR camera that observes those lights. The sensor bar itself normally does not pair over Bluetooth or report its own status to the PC. The UI must report whether valid IR tracking data is arriving; it must not claim to detect that the bar is powered when it cannot.

### 3.2 System-level input

“System-level” means the Wii Remote is not handled only by the home screen. Its input reaches the focused application through the standard session input route. It must work in:

- CatosTV Home, Settings, Store, Recents, CatTube, and Catfyn.
- Supported Linux desktop and browser applications launched by CatosTV.
- Android TV applications in the CatosTV Android runtime.
- Supported full-screen games or applications where the app accepts mapped keyboard, pointer, or game-controller input.

The operating system may retain reserved global actions such as Home, Back, and Quick Settings, but those actions must be explicit, documented, and remappable. Avoid stealing ordinary app controls unless the user enabled that behavior.

### 3.3 Streaming compatibility

“Compatible” is not the same as “a tile exists” or “the sign-in page opens.” Each provider must be evaluated for app availability, account sign-in, protected playback, audio and subtitles, remote operation, and playback quality on the actual supported hardware and distribution image.

Mark each provider as **Verified**, **Partially verified**, **Blocked by provider/device requirements**, or **Untested**. Never describe the entire service list as fully supported while one or more target services remain blocked or untested.

Full playback may depend on provider approval, Android device certification, Widevine provisioning and license terms, HDCP, browser support, codec support, hardware security, account region, subscription tier, and the provider’s own policies. Do not promise 4K, HDR, or every title unless the exact combination has been verified and is supported by the provider.

## 4. Non-negotiable engineering and legal constraints

- Use official provider apps or supported web clients. Do not scrape, rehost, proxy, or reverse engineer provider APIs.
- Do not bypass DRM, defeat HDCP, spoof device certification, patch a content decryption module, extract proprietary keys, or bundle Widevine components without the required license and distribution rights.
- Treat Widevine integration as a licensed platform capability. A public open-source fork cannot manufacture hardware-backed Widevine L1 credentials or provider certification.
- If a service cannot legally or technically support the current x86-64/Waydroid configuration, record the blocker and investigate a supported platform path. Do not disguise a blocked route as completed compatibility.
- Do not store provider credentials, cookies, tokens, or test-account data in the repository, logs, screenshots, or issue reports.
- Keep the Wii Remote service least-privileged. Do not grant a general-purpose daemon unrestricted root access simply to inject pointer events.
- Preserve existing CatosTV navigation behavior and do not regress existing remotes, gamepads, keyboard use, HDMI-CEC, or phone remote features.

## 5. Architecture plan

### 5.1 Audit the existing input stack first

Map the existing flow from Bluetooth discovery through device input, CatosTV input normalization, the compositor/session, and each application runtime. Specifically locate:

- Existing Bluetooth settings, pairing and device status UI.
- The current input daemon and any shared input-event types.
- Current controller mappings and global Home, Back, and Quick Settings handling.
- Existing mouse mode for apps that need a pointer.
- Wayland compositor and seat input code.
- Android / Waydroid input forwarding and permission setup.
- Settings persistence, config migration, localization, diagnostics, packaging, and ISO build overlays.

Extend these paths rather than building an independent remote subsystem. Produce a short architecture note in the fork describing which existing components own discovery, event normalization, pointer injection, global shortcuts, and Android forwarding.

### 5.2 Wii Remote transport and device layer

Prefer the Linux-supported Bluetooth and input stack already available to the distribution:

- Use BlueZ for Bluetooth discovery and connection management.
- Check the shipped kernel configuration for the Nintendo Wii peripheral HID driver, usually named hid-wiimote.
- Use the existing kernel input interfaces for standard button and motion data where they cover the need.
- Use xwiimote / libxwiimote or another maintained, license-compatible interface only where required for IR reports, supported extensions, or features not exposed by the kernel input interface.
- Do not add a custom raw Bluetooth protocol implementation unless the audit demonstrates a concrete missing capability and an established library cannot provide it.

The Wii Remote service should produce one normalized event stream for the rest of CatosTV. Include device identity, connection state, battery state when available, button press and release, repeated press, accelerometer / gyroscope data when available, IR points, extension data, rumble state, and LEDs. Normalize hardware differences at this boundary so UI and app-routing code do not depend on a specific remote revision.

### 5.3 Shared session input router

Build on the existing input daemon and compositor/session path. A single normalized event should be routed to one or more explicitly selected destinations:

- CatosTV shell navigation.
- The current Wayland application through compositor-owned seat events or the project’s supported virtual-input mechanism.
- The Android input path for the currently focused Android app.
- An optional game-controller path when an app expects controller events.

Use compositor-native input routing where possible. For Android, use the supported Android/Waydroid input device path or a tightly scoped virtual input device that Android can consume. Avoid low-frequency shell commands as the main event path; pointer movement and held-button state need a persistent, low-latency channel.

Define ownership and precedence for global shortcuts. Ensure only one layer consumes a physical event unless intentional fan-out is configured. Prevent duplicate navigation, repeated key-down events, stuck buttons, and feedback loops where a generated event is read again as physical input.

On disconnect, suspend, app crash, or daemon restart, emit release events for all held buttons and stop rumble. Reconnect must restore the configured profile without requiring a full system restart.

### 5.4 IR pointer and hand cursor

The Wii Remote points by observing the sensor bar’s IR emitters. Convert the reported IR points into normalized display coordinates, then map them to the active display and compositor pointer.

- Render the classic Wii system pointer hand, matching the Wii reference in silhouette, proportions, orientation, color, edge treatment, hotspot, size, and hover / pressed / inactive states. Do not use CatosTV’s existing hand cursor as a substitute if it differs from the Wii pointer.
- Route that Wii-specific visual through CatosTV’s existing system cursor ownership and rendering path where possible, so the same pointer appears consistently in the shell and apps that use the system cursor. Add a Wii-specific asset or renderer only where the existing cursor system cannot express the required appearance.
- Use a legitimately sourced asset or create a clean implementation from an approved visual reference. Do not extract proprietary assets from firmware or game files. Record the asset source and license in the repository.
- Keep pointer styling consistent in Home, settings, Android, and Linux apps. Where the client app draws its own cursor, use the system pointer appearance or follow the client’s standard cursor integration instead of painting a second cursor on top.
- Support one-point and two-point tracking behavior as exposed by the driver. Use a stable tracking point; handle loss, reacquisition, and noisy readings without jumps.
- Provide orientation selection / calibration for sensor bars placed above or below the display.
- Provide screen-edge calibration, center reset, sensitivity, speed, smoothing, acceleration, dead zone, and optional axis inversion.
- Include an on-screen calibration flow that can be completed from the remote itself.
- Display a clear “IR tracking not detected” message when no reliable IR reports arrive. Explain that the powered sensor bar should be centered near the display. Keep buttons usable even when pointing is unavailable.
- Pointer movement must pause or disappear according to current CatosTV pointer conventions when the remote is idle or a non-pointer app is focused. Do not leave a stale Wii pointer over protected playback or the shell if the current pointer mode normally hides it.

Document that IR pointer tracking requires a sensor bar or another suitable IR emitter arrangement. The remote’s accelerometer can be offered as an optional pointer fallback, but it must not be presented as equivalent to sensor-bar pointing.

### 5.5 Button, motion, and extension support

Initial standard button set:

- D-pad up, down, left, and right.
- A, B, 1, 2, Plus, Minus, and Home.
- Battery, LEDs, and rumble where exposed.

Optional extension support should be modular:

- Nunchuk stick, C and Z buttons, and accelerometer.
- Classic Controller controls.
- Wii MotionPlus gyroscope.
- Other compatible extensions only when the driver identifies and exposes them reliably.

Support standard press, release, repeat, long-press, and configurable chord actions. Calibrate analog values with dead zones, scaling, and axis inversion. For motion-based actions, include sensitivity, smoothing, neutral reset, and a way to disable motion input entirely. Do not make motion gestures the only way to perform a core task.

## 6. User interface plan

### 6.1 Bluetooth → Wii Remote section

Add a dedicated **Wii Remote** section directly under the Bluetooth connection area. It should use existing CatosTV settings components, typography, spacing, icons, focus rings, navigation behavior, and localization patterns.

Show:

- Connection state and remote name / revision when available.
- Battery level or “not reported.”
- Connect, reconnect, disconnect, forget, and test controls.
- Pairing instructions that match the shipped BlueZ behavior. Include a no-PIN / connect mode if required by the supported stack.
- A pointer preview of the Wii-specific hand, matching the classic Wii system pointer rather than the existing CatosTV cursor when the two differ.
- IR tracking status and a calibration action.
- Rumble and LED test actions with visible confirmation.
- Clear troubleshooting guidance for unsupported hardware, missing driver, failed pairing, or missing IR data.

Do not show a false “sensor bar connected” status. Show “IR signal detected” or “No IR signal detected.”

### 6.2 Pointer settings

Provide settings for:

- Pointer enabled / disabled.
- Sensitivity / speed.
- Acceleration.
- Smoothing.
- Dead zone and jitter filter.
- Display selection and calibration bounds.
- Sensor bar position: above or below screen.
- Axis inversion.
- Recenter / recalibrate.
- Motion pointer fallback, disabled by default unless the user opts in.

Store settings in the same user-level settings system as existing CatosTV options. Include default values, versioned migrations, validation bounds, reset-to-default, and persistence across restart and update.

### 6.3 Button remapping

Offer a guided mapping UI: select an action, press the desired Wii Remote button or chord, confirm, and show conflicts before saving. Include:

- A factory-default profile that matches CatosTV’s existing navigation conventions.
- A TV navigation profile.
- A pointer / mouse profile.
- A game profile.
- User-created profiles, with rename, duplicate, reset, and delete.
- Optional per-app overrides, built on top of a reliable global default.

Possible actions include navigation, OK, Back, Home, Quick Settings, media controls, pointer click / right click, scroll, keyboard keys, launch app, and supported gamepad buttons. Explain that arbitrary application behavior depends on the focused app accepting that input type.

Add a conflict resolver for two physical controls mapped to the same exclusive system action. Permit intentional duplicates for accessibility if the user confirms. Make global Home / Back mappings configurable but retain a safe way to return to the shell.

## 7. Streaming application compatibility plan

### 7.1 Build a provider integration catalog

Represent providers as data and launch configuration, not ad hoc special cases scattered through the UI. Each provider record should include:

- Display name, icon source, package / web target, and launch method.
- Whether it is a first-party CatosTV app, Android TV app, official web app, or user-installed app.
- Supported input modes: focus navigation, buttons, pointer, keyboard, and media keys.
- Required runtime, account, region, service plan, and device requirements.
- DRM / HDCP requirements as publicly documented.
- Last verified date, tested OS/runtime/browser/app version, hardware, video codec, resolution, audio, and subtitle result.
- Compatibility status and a concise explanation when limited or blocked.

Keep the data schema flexible so providers can be added without inventing a new UI implementation each time. Do not download provider logos or application packages from unofficial mirrors. Follow the provider’s brand and distribution requirements.

### 7.2 Provider order and integration path

For each provider, use this order:

1. Check whether the official Android TV app is available and allowed on the actual Android runtime and device certification state.
2. Check whether the official web service works in a browser officially supported on the CatosTV Linux image.
3. Use the existing CatTube / Catfyn integration where it already provides the service’s supported experience.
4. If no supported route works, record a provider or platform blocker and do not ship a workaround that bypasses DRM or certification.

Target provider set:

| Provider | Existing / likely route to evaluate | Required validation |
| --- | --- | --- |
| YouTube | Keep CatTube as the first-class CatosTV experience; evaluate official Android TV app where useful | Search, account flow, captions, playback, phone link, and Wii Remote |
| Netflix | Official Android TV app and officially supported Linux web route | Sign-in, protected playback, quality, subtitles, audio, seek, and provider-supported device status |
| Crunchyroll | Official Android TV app and official web route | Catalog, sign-in, episode playback, subtitles, language selection, and remote navigation |
| Hulu | Official Android TV app and official web route | Availability by region, protected playback, live / on-demand behavior, subtitles, and remote controls |
| Disney+ | Official Android TV app and official web route | Device eligibility, protected playback, quality, profiles, subtitles, and remote controls |
| Amazon Prime Video | Official Android TV app and official web route | Protected playback, quality, subtitles, account state, and remote controls |
| Twitch | Official Android TV / web route | Live playback, chat where supported, channel navigation, and controls |
| Additional services | Add through the provider catalog after the first set is stable | Do not claim support until tested against the same acceptance rubric |

### 7.3 DRM and device feasibility gate

Before implementing service launchers, write down the real content path for the target fork:

- Identify whether the provider will support the current Waydroid image and whether the Android runtime is certified as needed.
- Verify what Widevine level is available and whether the runtime has legitimately provisioned the necessary client and hardware protection.
- Check HDCP and display-link requirements where the provider requires them.
- Check whether the provider supports the selected Linux browser and its resolution limits.
- Check hardware decode support for the actual CPU / GPU and codecs.
- Use a provider-supported device or platform for tests; never use test-only DRM licenses as proof of production playback.
- If certification or licensing is unavailable, document the gap and propose supported hardware / platform choices as a separate product decision.

The current upstream Android documentation says its Android environment has Widevine L3 and that Netflix, Prime Video, and Disney+ may refuse playback, remain loading, or fall to low quality. Treat that as a high-priority feasibility issue, not as a missing tile or input bug.

### 7.4 Compatibility rubric

A provider is **Verified** only when the test record confirms all required steps for its declared route:

1. Provider app or page is obtained from an official channel.
2. App opens and presents a usable TV interface.
3. Sign-in works without unsupported credential extraction.
4. A representative protected title plays with stable audio/video.
5. Pause, resume, seek, and exit work.
6. Subtitles / captions and audio-track selection work where offered.
7. The Wii Remote’s expected buttons work in the app; hand-pointer interaction works if the app accepts a pointer.
8. Resolution / HDR / codec results are measured and accurately labeled.
9. The test is repeated after a clean boot and documented with software and hardware versions.

Use a test account owned by the tester. Do not put credentials or screenshots showing personal account details in the repo. If only the site shell works but video playback fails, mark it blocked or partial rather than supported.

## 8. Implementation phases and exit criteria

### Phase 0 — Repository audit and feasibility spike

**Work**

- Confirm target fork, base commit, working tree state, build requirements, and current release channel.
- Map current input, Bluetooth, compositor, Android, and settings code.
- Verify kernel and BlueZ Wii Remote support in the actual ISO.
- Connect one standard Wii Remote on a development build and capture device capabilities.
- Verify IR report availability with a powered sensor bar.
- Test one representative Linux browser stream and one Android streaming app without attempting any DRM bypass.
- Create a provider matrix with current observed status and exact blockers.

**Exit criteria**

- Baseline builds successfully or existing failures are clearly recorded.
- The input route and ownership points are known.
- The Wii Remote can be connected or a specific stack blocker is identified.
- The streaming feasibility gate has a written answer for each initial provider.
- No architecture change is started based on assumed L1 / certification availability.

### Phase 1 — Wii Remote discovery and lifecycle

**Work**

- Add remote discovery and connection state to the existing Bluetooth/session services.
- Implement connect, reconnect, disconnect, forget, battery and capability reporting.
- Add pairing progress, timeouts, errors, and recoverable retry behavior.
- Ensure unplugged, asleep, out-of-range, low-battery, suspend, and daemon restart states do not leave held inputs active.

**Exit criteria**

- The remote connects and disconnects repeatedly using the TV UI.
- Status persists accurately after restart.
- Existing Bluetooth remotes and controllers continue working.
- No stuck keys, stuck clicks, or orphaned rumble occurs.

### Phase 2 — Wii Remote settings, mapping, and pointer

**Work**

- Add Settings → Bluetooth → Wii Remote.
- Add the button test screen, remapping UI, profiles, persistence, and conflict checks.
- Add IR pointer calibration, pointer tuning, center reset, and status messaging.
- Implement the Wii-specific hand pointer to match the classic Wii system pointer, then integrate it with CatosTV’s cursor rendering path and verify appearance against an approved Wii reference.
- Add optional accelerometer / MotionPlus features only after the base button and IR path is stable.

**Exit criteria**

- User can pair, calibrate, remap, save, reset, and use a remote without a keyboard or shell.
- The pointer maps accurately to the display and recovers from lost IR.
- The Wii Remote’s hand pointer matches the classic Wii system pointer instead of substituting CatosTV’s current hand cursor when they differ.
- Buttons work even when the IR bar is absent or not detected.

### Phase 3 — System-wide input routing

**Work**

- Route normalized Wii Remote input to the focused Wayland application and shell.
- Define global shortcut precedence and configurable behavior.
- Forward mapped button and pointer events to Android TV / Waydroid.
- Provide an optional gamepad-compatible output for applications that need it.
- Prevent event duplication, loops, and held-key state leaks.
- Confirm the mapping profiles apply consistently across CatosTV and third-party apps.

**Exit criteria**

- Navigation and pointer input work in first-party CatosTV apps, Linux apps, browsers, and Android apps.
- Android apps receive button and pointer input through the normal focused-app path.
- Global shortcuts continue to work from every tested runtime and remain remappable.
- Apps that intentionally capture controller input continue to receive it according to the selected profile.
- Disconnect and focus-change tests never leave controls stuck.

### Phase 4 — Streaming provider integrations

**Work**

- Add provider catalog entries and launch surfaces only after deciding each supported official route.
- Reuse CatosTV’s Android and browser app lifecycle rather than starting unmanaged windows.
- Make provider launch, return-to-home, recents, volume, and Wii Remote behavior consistent.
- Add per-provider status and diagnostics without collecting credentials.
- Verify playback on the target hardware and update compatibility records.

**Exit criteria**

- Each provider has an evidence-backed status and exact tested route.
- Providers labeled Verified pass the compatibility rubric.
- Blocked services show accurate reasons and do not appear as fully supported.
- No DRM, certification, or provider-policy bypass is shipped.

### Phase 5 — Packaging, documentation, and release readiness

**Work**

- Add required kernel / userspace dependencies and service configuration to the ISO build.
- Keep package versions and licenses traceable.
- Add settings strings to every supported locale.
- Update README, MANUAL, ANDROID, troubleshooting, and release notes.
- Add safe diagnostics for Bluetooth, input, IR, Android, and provider playback failures.
- Test clean install, upgrade, settings migration, rollback or recovery, and restart behavior.

**Exit criteria**

- A clean ISO build contains the feature and all required runtime pieces.
- Upgrade preserves the Wii Remote profile and provider launch configuration.
- Documentation matches the shipped behavior and states all hardware / service limits.
- No secrets, tokens, account data, or unlicensed binaries are added to source control or ISO packaging.

## 9. Test plan

### 9.1 Unit tests

Add coverage for:

- Button normalization for each supported remote revision.
- Press / release / repeat / long-press / chord state transitions.
- Mapping validation, conflicts, persistence, reset, and config migration.
- IR coordinate normalization, calibration bounds, smoothing, jitter filtering, axis inversion, orientation, and tracking loss.
- Device disconnect / reconnect and synthetic release behavior.
- Shortcut precedence and preventing generated events from being re-ingested.
- Provider metadata validation and compatibility-status transitions.

### 9.2 Integration and session tests

Use synthetic input and a controlled compositor test harness to verify:

- Focused-app routing and focus-change behavior.
- CatosTV system shortcuts during shell, Linux, browser, and Android use.
- Android receives the intended key, click, pointer motion, and release events.
- Optional gamepad mapping does not double-deliver button events.
- No input path requires root-only access beyond the narrowly scoped device boundary.
- Sensor loss does not interrupt button navigation.
- Settings survive service restart, UI restart, system restart, and an update.

### 9.3 Hardware matrix

At minimum test:

- Standard Wii Remote and Wii Remote Plus variants available to the team.
- Bluetooth adapters supported by the distro’s shipped BlueZ / kernel stack.
- Sensor bar above and below display, different display resolutions, and multiple screen edges.
- Intel and AMD graphics, plus NVIDIA modes that the fork officially supports.
- 1080p and 4K displays; do not infer 4K streaming availability from display output alone.
- Suspend / resume, cold boot, Bluetooth reconnect, low battery, IR obstruction, and multi-remote behavior if supported.
- A mouse, keyboard, gamepad, existing Bluetooth remote, HDMI-CEC remote, and phone remote to detect regressions.

### 9.4 Service matrix

For each streaming provider, record:

- Date, region, device model, CPU / GPU, display connection, OS commit, browser or Android version, app version, and account plan.
- App acquisition source and route.
- Sign-in result, title playback result, playback duration, codec, resolution, HDR, dropped frames, and audio behavior.
- Captions, audio track, seek, pause, resume, app exit, and return-to-shell behavior.
- Wii Remote buttons and pointer behavior in every tested app.
- Exact error message or provider restriction for failures.

Never put a password, cookie, access token, or personal profile data in these records.

## 10. Accessibility, privacy, and reliability

- Keep a keyboard and standard controller fallback for every setup and recovery action.
- Offer adjustable pointer speed, smoothing, dead zone, and remapping to support different mobility needs.
- Avoid requiring motion gestures for essential navigation.
- Make pairing discoverable only during an explicit user action; stop scans after a short timeout.
- Store only device metadata and user settings. Do not log Bluetooth identifiers unless needed for a local diagnostic and clearly disclosed.
- Make diagnostic logs redact account identifiers, URLs containing tokens, and Android package data that could be sensitive.
- Provide a clear “forget remote” action and remove associated mapping profiles only after confirmation.
- Keep remote operation local. No account, cloud service, or telemetry should be required for Wii Remote features.

## 11. Documentation and repository deliverables

The implementation should update:

- **README:** concise feature summary and supported hardware / service status link.
- **MANUAL:** pairing, sensor bar placement, calibration, button mapping, reconnect, and troubleshooting.
- **ANDROID guide:** actual provider behavior and Widevine / certification constraints for the shipped runtime.
- **Settings localization files:** all visible strings, errors, help, and accessibility labels.
- **Architecture note:** input path, event ownership, Android forwarding, permissions, and provider catalog model.
- **Test report:** hardware matrix and provider compatibility results, with personal details removed.
- **Release notes:** new settings, known limitations, and migration behavior.

## 12. Acceptance checklist

The work is ready for release only when all applicable items below are true:

- [ ] The actual fork and base commit are recorded, and the clean baseline build result is known.
- [ ] A Wii Remote can be connected, disconnected, forgotten, and reconnected from the dedicated settings area.
- [ ] Standard remote buttons work in CatosTV and every supported app runtime.
- [ ] IR pointer works with a suitable powered sensor bar, and calibration / sensitivity / smoothing persist.
- [ ] The Wii Remote shows a hand pointer matching the classic Wii system pointer; the current CatosTV hand cursor is not substituted when it differs.
- [ ] The Wii pointer appearance is consistent in the shell and supported apps, and its source / license is recorded.
- [ ] Button remapping and profile selection work without breaking a reliable way to return Home.
- [ ] No button or pointer event is duplicated, stuck, or lost after focus changes or reconnect.
- [ ] Android apps receive the same intended system-level controls as Linux apps, subject to each app’s input support.
- [ ] Existing controllers, Bluetooth remotes, HDMI-CEC, phone remote, and keyboard controls still work.
- [ ] Every target provider has an honest status and test record.
- [ ] “Verified” streaming entries pass the full playback rubric on the named hardware and supported route.
- [ ] DRM, HDCP, certification, and provider requirements have not been bypassed.
- [ ] Documentation, locale strings, packaging, diagnostics, and release notes match the shipped behavior.
- [ ] No credentials, proprietary keys, or unlicensed components are committed.

## 13. Instructions for the coding agent

Work in small, reviewable changes. Before coding, inspect the repository and report the actual architecture and any conflicts between this plan and the fork. Keep the plan’s user-visible goals, but adapt file names and implementation points to the checked-out code.

Do not mark a feature complete because a settings page, app icon, or mock event exists. Demonstrate the entire path from physical remote or official service route to actual focused-app behavior. Run the project’s existing build and test commands after relevant implementation changes, and include the exact results in the final report. If the requested behavior is blocked by missing provider approval, device certification, licensed DRM, hardware, or an unavailable driver, stop that specific implementation path, document evidence, and propose the nearest legitimate alternative.

For Grok Build, use the configured Claude Opus 5.6 / Extra High reasoning profile if available. If that model/profile is not exposed in the environment, state the actual configured model and continue with the same plan; do not silently claim a different model was used.

## 14. Reference material

Use these links to re-check the current upstream and platform documentation during implementation:

- CatosTV upstream repository: https://github.com/CatosTV/CatOSTV
- CatosTV README and supported app stack: https://github.com/CatosTV/CatOSTV/blob/main/README.md
- CatosTV Android runtime and streaming limitations: https://github.com/CatosTV/CatOSTV/blob/main/ANDROID.md
- CatosTV manual and current navigation / mouse behavior: https://github.com/CatosTV/CatOSTV/blob/main/MANUAL.md
- CatosTV Cargo workspace and Rust architecture: https://github.com/CatosTV/CatOSTV/blob/main/Cargo.toml
- Linux Wii Remote HID driver configuration: https://linux.googlesource.com/linux/kernel/git/bluetooth/bluetooth-next/+/refs/heads/bluetooth-next/drivers/hid/Kconfig
- XWiimote Linux userspace stack: https://github.com/xwiimote/xwiimote
- Google Widevine DRM overview and licensing model: https://developers.google.com/widevine/drm/overview
- Netflix supported browsers and Linux limitations: https://help.netflix.com/en/node/30081

