# Changelog

## 0.2.1-preview.1

- Windows x64 unsigned preview (build 6). The portable ZIP includes XUN 0.7.0.

- Preview which rule matches a destination, follow the decision back to the draft and export a redacted report. DNS lookups are off by default in routing previews.
- Match new domains and their subdomains by default. Existing rules keep their original matching behavior.
- Review DNS servers in priority order and test an individual server or a local Hosts mapping before saving.

## 0.2.0
- Use `eno7ee/xun` for core updates and `eno7ee/xun-desktop` for desktop releases.
- Pin the bundled XUN core to 0.7.0.
- Set the application identifier to `io.github.eno7ee.xun-desktop`. Check login items, URL associations and local settings when upgrading an existing installation.
