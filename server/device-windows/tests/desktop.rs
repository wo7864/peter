//! 실제 데스크톱에서 읽기만 하는 확인(입력은 보내지 않는다). 화면이 있는 Windows에서만 의미가 있어
//! 기본으로는 건너뛴다: `cargo test -p device-windows -- --ignored`

#![cfg(windows)]

use device_windows::WindowsDesktop;

#[tokio::test]
#[ignore = "needs an interactive Windows desktop"]
async fn reads_windows_screen_and_ui_tree() {
    let desktop = WindowsDesktop::default();

    let screen = match desktop.virtual_screen().await {
        Ok(screen) => screen,
        Err(error) => panic!("{error}"),
    };
    assert!(!screen.is_empty());

    let windows = match desktop.windows().await {
        Ok(windows) => windows,
        Err(error) => panic!("{error}"),
    };
    assert!(!windows.is_empty(), "no visible windows");

    let frame = match desktop.capture(screen, 1280).await {
        Ok(frame) => frame,
        Err(error) => panic!("{error}"),
    };
    assert!(frame.width.max(frame.height) <= 1280);
    assert_eq!(
        (frame.device_width, frame.device_height),
        (screen.width(), screen.height())
    );
    assert!(!frame.bytes.is_empty());

    let tree = desktop.ui_tree(windows[0].handle, 25, 300).await;
    assert!(tree.is_ok(), "{:?}", tree.err());
}
