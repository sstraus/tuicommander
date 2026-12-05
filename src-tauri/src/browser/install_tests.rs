use super::*;

fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

fn present<'a>(list: &'a [&'a str]) -> impl Fn(&Path) -> bool + 'a {
    move |path| list.iter().any(|item| Path::new(item) == path)
}

// Catches: Chromium or Edge winning over an installed Chrome because the platform list
// (Design Mode's order) puts Chromium before Edge.
#[test]
fn chrome_beats_edge_beats_chromium_whatever_the_platform_order() {
    let all = ["/a/Chromium", "/a/Microsoft Edge", "/a/Google Chrome"];
    let found = resolve_in(None, paths(&all), present(&all)).unwrap();
    assert_eq!(found.path, Path::new("/a/Google Chrome"));
    let two = &all[..2];
    let found = resolve_in(None, paths(&all), present(two)).unwrap();
    assert_eq!(found.kind, Some(BrowserKind::Edge));
    let one = &all[..1];
    let found = resolve_in(None, paths(&all), present(one)).unwrap();
    assert_eq!(found.kind, Some(BrowserKind::Chromium));
}

// Catches: a candidate that is not installed being returned just because it ranks first.
#[test]
fn missing_candidates_are_skipped() {
    let all = ["/a/Google Chrome", "/a/Chromium"];
    let found = resolve_in(None, paths(&all), present(&all[1..])).unwrap();
    assert_eq!(found.path, Path::new("/a/Chromium"));
}

// Catches: the TUIC_DESIGN_CHROME override ignored in favour of an installed Chrome.
#[test]
fn override_wins_over_installed_browsers() {
    let installed = ["/a/Google Chrome", "/custom/brave"];
    let found = resolve_in(
        Some(PathBuf::from("/custom/brave")),
        paths(&installed[..1]),
        present(&installed),
    )
    .unwrap();
    assert_eq!(found.path, Path::new("/custom/brave"));
    assert_eq!(found.kind, None);
}

// Catches: a stale override pointing nowhere blocking every other browser.
#[test]
fn override_that_does_not_exist_falls_through() {
    let installed = ["/a/Google Chrome"];
    let found = resolve_in(
        Some(PathBuf::from("/gone")),
        paths(&installed),
        present(&installed),
    )
    .unwrap();
    assert_eq!(found.path, Path::new("/a/Google Chrome"));
}

// Catches: no browser panicking or returning an empty path instead of a typed error with guidance.
#[test]
fn no_browser_is_a_typed_error_with_install_guidance() {
    let error = resolve_in(None, paths(&["/a/Google Chrome"]), |_| false).unwrap_err();
    assert_eq!(error, InstallError::NotInstalled);
    assert_eq!(error.code(), "browser_not_installed");
    let text = error.to_string();
    assert!(text.contains("Install Google Chrome"), "{text}");
    assert!(text.contains("TUIC_DESIGN_CHROME"), "{text}");
}

// Catches: moving the list changing Design Mode, which takes the first match in this order.
#[test]
fn design_mode_list_keeps_platform_order() {
    let list = platform_candidates();
    #[cfg(target_os = "macos")]
    {
        let names: Vec<_> = list.iter().map(|p| kind_of(p)).collect();
        assert_eq!(
            names[..3],
            [
                BrowserKind::Chrome,
                BrowserKind::Chromium,
                BrowserKind::Edge
            ]
        );
    }
    assert_ne!(list, [] as [std::path::PathBuf; 0]);
}

#[test]
fn kind_is_read_from_the_file_name() {
    assert_eq!(
        kind_of(Path::new("/usr/bin/chromium-browser")),
        BrowserKind::Chromium
    );
    assert_eq!(kind_of(Path::new(r"C:\x\msedge.exe")), BrowserKind::Edge);
    assert_eq!(
        kind_of(Path::new("/usr/bin/google-chrome")),
        BrowserKind::Chrome
    );
}

// Catches: the downloaded build winning over an installed browser, or being ignored when
// nothing is installed.
#[test]
fn downloaded_build_is_only_the_last_resort() {
    let downloaded = PathBuf::from("/data/chrome-for-testing/1/chrome");
    let found = with_downloaded(InstallError::NotInstalled, Some(downloaded.clone())).unwrap();
    assert_eq!(found.path, downloaded);
    assert_eq!(
        with_downloaded(InstallError::NotInstalled, None),
        Err(InstallError::NotInstalled)
    );
    // resolve_in never consults it: an installed browser is returned before the fallback.
    let all = ["/a/Google Chrome"];
    assert_eq!(
        resolve_in(None, paths(&all), present(&all)).unwrap().path,
        Path::new("/a/Google Chrome")
    );
}
