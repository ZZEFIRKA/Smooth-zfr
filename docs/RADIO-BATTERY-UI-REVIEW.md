# Receiver battery UI review

Open **Settings > Panels > Device battery > Choose** (or **Sound > Wireless devices**). The sheet lists USB receivers separately from Bluetooth and still works with Bluetooth disabled. Pin one device to the existing status slot; ordinary stored Bluetooth selections and existing WirelessBattery.exe tray symbols are unchanged.

A receiver uses its stable backend identity, model symbol and measured percentage. Calibrated estimates display **≈**; unavailable values have no percentage. Charging is indicated only when reported. Unplugging a pinned device keeps its explicit selection and an unavailable row, so it can reconnect or be unpinned. A new scan replaces the old result; a hung scan cannot retain a numeric badge indefinitely. A unique verified physical container can combine Bluetooth and receiver observations, never a shared product name or an ambiguous container.

Expected checks: with Bluetooth off, pin a measured receiver and confirm the icon, charge strip and percentage; remove the device and confirm no stale value or wrong same-name device appears. Reconnect and confirm the selection resumes. Test existing paired Bluetooth devices and third-party tray icons as before. Provider support depends on the device and its available read-only telemetry.
