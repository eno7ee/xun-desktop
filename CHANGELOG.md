# Changelog

## 0.3.0-preview.4

- Windows x64 unsigned preview (build 12). The portable ZIP includes XUN 0.7.0 and the starter GeoSite database.
- The new TSX interface and Rust backend retain your Settings drafts when you close and reopen the window. This build includes the changes listed under preview.3, which was not published.
- Desktop packaging now keeps source maps out of release uploads.

## 0.3.0-preview.3

- Windows x64 unsigned preview (build 11). The portable ZIP includes XUN 0.7.0 and the starter GeoSite database.
- The main window and Settings now use the NSH TSX interface with the Rust backend. Reopening Settings keeps your drafts and closes the previous error dialog.
- Resume unfinished routing rules, DNS entries and rule imports after closing Settings. Opening a rule from a node leaves your current edits intact.
- Review how many selected nodes are outside the current filter before deleting them. Shared QR codes stay hidden until you reveal them each time.
- Updated the local QR code decoder and its cache dependency.
- Kernel installation checks the staged copy and cancels if the selected file or destination changes. Normal exit waits for pending file operations to finish.
- Update checks ignore incomplete uploads. Windows x64 previews are now labeled as unsigned.
- Restoring the advanced view keeps the window centered. Searching logs with mixed Unicode text no longer risks interrupting the log view.

## 0.3.0-preview.2

- Windows x64 unsigned preview (build 10). The portable ZIP includes XUN 0.7.0 and the starter GeoSite database.
- Keep the UUID field and action buttons in place while correcting address and port errors, even in a short window with larger text.
- Keep quick switch actions visible while filtering nodes. Scroll through long lists in small windows.
- See validation errors next to the target in routing and DNS checks. Return to routing rules with your filter intact.
- Keyboard focus is easier to see on selected controls. Update dialogs show when cancellation is pending, and repeated failures keep the latest notification action.

## 0.3.0-preview.1

- Windows x64 unsigned preview (build 9). The portable ZIP includes XUN 0.7.0 and the starter GeoSite database.
- Start or cancel a node check from the Diagnostics overview. Use notification actions to open Diagnostics or review system proxy settings.
- After a restart, XUN asks you to review proxy settings if they differ from its last recorded changes. It leaves those settings in place.
- Use arrow keys to switch sections in Import, Routing and Diagnostics. Keyboard focus changes the control's background without adding a border.
- Reopen the fixed outbound node picker with a clear search field. Press Escape to keep the previous selection.

## 0.2.1-preview.3

- Windows x64 unsigned preview (build 8). The portable ZIP includes XUN 0.7.0 and a starter GeoSite database with 16 categories and 117 domain entries.
- Preview routing presets offline on a fresh installation. The starter database has limited regional and ad coverage. Existing installations can restore it from the rule library settings.
- Download GeoIP or a full community GeoSite database on demand. Update either library or both, cancel a download, and skip unchanged files.
- Search local categories in routing, DNS and Hosts. Presets change the draft only after confirmation.
- Keep dialog actions at the lower right and within reach when text is enlarged. The node import dialog expands for the link preview.

## 0.2.1-preview.2

- Windows x64 unsigned preview (build 7). The portable ZIP includes XUN 0.7.0.
- Keep console controls in place while the core starts, stops or reports an error. Open the affected port directly, save a replacement and retry when ready.
- Review the full startup error locally in Diagnostics. Redacted reports omit the original error text.
- See the default route and matching rule at a glance. Expand presets, DNS details and running configuration comparisons when needed.
- See when saved settings take effect beside the save button. Clipboard and QR code import now sit together above the link field.

## 0.2.1-preview.1

- Windows x64 unsigned preview (build 6). The portable ZIP includes XUN 0.7.0.

- Preview which rule matches a destination, follow the decision back to the draft and export a redacted report. DNS lookups are off by default in routing previews.
- Match new domains and their subdomains by default. Existing rules keep their original matching behavior.
- Review DNS servers in priority order and test an individual server or a local Hosts mapping before saving.

## 0.2.0
- Use `eno7ee/xun` for core updates and `eno7ee/xun-desktop` for desktop releases.
- Pin the bundled XUN core to 0.7.0.
- Set the application identifier to `io.github.eno7ee.xun-desktop`. Check login items, URL associations and local settings when upgrading an existing installation.
