---
name: mobile-test
description: End-to-end iOS Simulator and Android Emulator testing workflow (boot, install, UI tree inspection, taps/swipes, deep links, screenshots, and crash log analysis).
allowed-tools: mobile_list_devices, mobile_boot, mobile_shutdown, mobile_install_and_launch, mobile_screenshot, mobile_ui_tree, mobile_tap, mobile_swipe, mobile_type, mobile_key, mobile_open_deeplink, mobile_logs, run_command, read_file
---
# Mobile Simulator & Emulator Testing Workflow (iOS + Android)

Follow this disciplined workflow when building, launching, and testing mobile apps on iOS Simulator (`xcrun simctl`) or Android Emulator/Device (`adb`):

1. **Discover Devices**:
   - Call `mobile_list_devices` first to see already-booted iOS Simulators, running Android emulators/devices, and available AVDs.
   - Reuse a booted device when available; otherwise call `mobile_boot(platform, device_id)` and verify it becomes ready.

2. **Build & Install**:
   - iOS: build via `run_command` (`xcodebuild -scheme ... -destination 'platform=iOS Simulator,id=...' build`), then call `mobile_install_and_launch(platform: "ios", app_path, bundle_id)`.
   - Android: build via `run_command` (`./gradlew assembleDebug`), then call `mobile_install_and_launch(platform: "android", app_path: "...debug.apk", bundle_id)`.

3. **Inspect Before Acting (Never Guess Pixels Blindly)**:
   - Call `mobile_ui_tree` to retrieve exact screen elements (`role`, `text`, `resource_id`, and `center=(x, y)` coordinates).
   - Call `mobile_screenshot` to visually verify layout, clipping, keyboard overlap, and safe areas.

4. **Execute Interactive User Flows**:
   - Use `mobile_tap`, `mobile_swipe`, `mobile_type`, `mobile_key` (`home`, `back`, `enter`, `rotate`), and `mobile_open_deeplink` to test onboarding, forms, navigation, and edge states.
   - After critical actions, capture a fresh `mobile_screenshot` and inspect `mobile_logs(filter: "Error|Exception|FATAL|crash")`.

5. **Report Grounded Evidence**:
   - Summarize tested device/OS, flows passed/failed, any crash stacktraces from `logcat`/iOS logs, and exact reproduction steps.
