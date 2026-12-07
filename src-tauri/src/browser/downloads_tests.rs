use super::*;

fn never(_: &Path) -> bool {
    false
}

// Catches: a page-suggested name with path parts writing outside the Downloads folder.
#[test]
fn a_suggested_name_cannot_leave_the_downloads_folder() {
    let dir = Path::new("/home/u/Downloads");
    for hostile in [
        "../../.ssh/authorized_keys",
        "..\\..\\evil.exe",
        "/etc/passwd",
        "a/b/c.txt",
    ] {
        let path = final_path(dir, hostile, never);
        assert_eq!(path.parent(), Some(dir), "{hostile} -> {path:?}");
    }
    assert_eq!(final_path(dir, "..", never), dir.join("download"));
}

// Catches: a second download of the same name overwriting the first.
#[test]
fn an_existing_name_gets_a_counter_before_the_extension() {
    let dir = Path::new("/d");
    let taken = |p: &Path| p == Path::new("/d/a.txt") || p == Path::new("/d/a (1).txt");
    assert_eq!(
        final_path(dir, "a.txt", taken),
        PathBuf::from("/d/a (2).txt")
    );
    assert_eq!(
        final_path(dir, ".bashrc", never),
        PathBuf::from("/d/bashrc")
    );
}

fn begin(guid: &str, name: &str) -> DownloadNotice {
    DownloadNotice::Begin {
        frame_id: "f".into(),
        guid: guid.into(),
        filename: name.into(),
    }
}

fn done(guid: &str) -> DownloadNotice {
    DownloadNotice::Progress {
        guid: guid.into(),
        received: 10,
        total: 10,
        state: DownloadState::Completed,
    }
}

// Catches: the completed file left under its GUID name instead of its real name in Downloads.
#[test]
fn completion_renames_the_guid_file_into_the_downloads_folder() {
    let mut tracker = Tracker::default();
    let renames = std::cell::RefCell::new(vec![]);
    let dir = Path::new("/d");
    tracker.apply(&begin("g1", "r.pdf"), dir, |_, _| true, never);
    let event = tracker
        .apply(
            &done("g1"),
            dir,
            |from, to| {
                renames
                    .borrow_mut()
                    .push((from.to_path_buf(), to.to_path_buf()));
                true
            },
            never,
        )
        .unwrap();
    assert_eq!(
        renames.into_inner(),
        vec![(PathBuf::from("/d/g1"), PathBuf::from("/d/r.pdf"))]
    );
    let BrowserEvent::Download { state, path, .. } = event else {
        panic!()
    };
    // Compared as paths: the host joins with its own separator (`/d\r.pdf` on Windows).
    assert_eq!(
        (state.as_str(), path.as_deref().map(Path::new)),
        ("completed", Some(Path::new("/d/r.pdf")))
    );
}

// Catches: another tab's download toast showing in this tab.
#[test]
fn progress_for_a_download_this_tab_did_not_start_is_ignored() {
    let mut tracker = Tracker::default();
    assert!(
        tracker
            .apply(&done("foreign"), Path::new("/d"), |_, _| true, never)
            .is_none()
    );
}
