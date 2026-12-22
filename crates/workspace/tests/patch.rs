use std::{fs, path::PathBuf};
use xiuer_workspace::{Error, Scope, create_practice, directory_id};

struct Project(PathBuf);
impl Project {
    fn new() -> Self {
        Self(create_practice().unwrap())
    }
    fn scope(&self, run: &str) -> Scope {
        Scope::new(&self.0, &directory_id(&self.0).unwrap(), "w", run).unwrap()
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const FILE: &str = "README.md";
const OP: &str = "1234567890abcdef1234567890abcdef";

#[test]
fn a14_invalid_edits_are_distinct_and_cannot_stage_a_file() {
    let p = Project::new();
    let file = p.0.join(FILE);
    let s = p.scope("r");
    let old = s.read(FILE).unwrap().read_token;
    for (text, from, to, reason) in [
        ("abc", "", "a", Error::EmptyText),
        ("aaaa", "aaa", "b", Error::Ambiguous),
        ("aa\nbb\naa", "aa", "b", Error::Ambiguous),
        ("abc", "x", "b", Error::NoMatch),
        ("abc", "a", "a", Error::NoChange),
        ("abc\r\nd\ne", "abc", "a", Error::MixedEol),
        ("abc", "a", "x\r\ny\n", Error::MixedEol),
        ("abc", "a", "a\0b", Error::NotText),
    ] {
        fs::write(&file, text).unwrap();
        let token = s.read(FILE).unwrap().read_token;
        assert_eq!(s.propose(FILE, &token, from, to).err(), Some(reason));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
    let token = s.read(FILE).unwrap().read_token;
    assert_eq!(
        s.propose(FILE, &old, "abc", "d").err(),
        Some(Error::StaleRead)
    );
    assert_eq!(
        p.scope("next").propose(FILE, &token, "abc", "d").err(),
        Some(Error::StaleRead)
    );
    assert_eq!(
        s.propose(FILE, &token, "a", &"z".repeat(131072)).err(),
        Some(Error::TooLarge)
    );
    for path in [".env", "../README.md", "a/../README.md", "README.md::$DATA"] {
        assert!(s.propose(path, &token, "a", "b").is_err());
    }
    assert_eq!(fs::read_dir(&p.0).unwrap().count(), 1);
}

#[test]
fn exact_preview_matches_verified_bytes_and_keeps_bom_and_crlf() {
    let p = Project::new();
    let file = p.0.join(FILE);
    fs::write(&file, "\u{feff}first\r\nsecond\r\nthird").unwrap();
    let s = p.scope("r");
    let doc = s.read(FILE).unwrap();
    let change = s
        .propose(FILE, &doc.read_token, "second\nthird", "next\nthird")
        .unwrap();
    assert_eq!(change.diff.first_line, 2);
    assert_eq!(change.diff.context_before, ["first"]);
    assert_eq!(change.diff.removed, ["second"]);
    assert_eq!(change.diff.added, ["next"]);
    assert_eq!(change.diff.context_after, ["third"]);
    assert!(!change.diff.new_final_newline);
    let digest = s.commit(&change, OP, |_| Ok(())).unwrap();
    assert_eq!(digest, change.after);
    assert_eq!(s.read(FILE).unwrap().sha256, digest);
    assert_eq!(
        fs::read(&file).unwrap(),
        "\u{feff}first\r\nnext\r\nthird".as_bytes()
    );
    assert_eq!(s.commit(&change, OP, |_| Ok(())), Err(Error::Conflict));
}

#[test]
fn a17_a_replaced_leaf_or_occupied_stage_is_untouched() {
    let p = Project::new();
    let file = p.0.join(FILE);
    let s = p.scope("r");
    let doc = s.read(FILE).unwrap();
    let proposal = s
        .propose(FILE, &doc.read_token, "npm start", "npm run dev")
        .unwrap();
    let occupied = p.0.join(format!(".xiuer-{OP}.tmp"));
    fs::write(&occupied, "outside").unwrap();
    assert!(s.commit(&proposal, OP, |_| Ok(())).is_err());
    assert_eq!(fs::read_to_string(&occupied).unwrap(), "outside");
    fs::remove_file(occupied).unwrap();
    fs::rename(&file, p.0.join("backup")).unwrap();
    fs::write(&file, &doc.text).unwrap();
    assert_eq!(s.commit(&proposal, OP, |_| Ok(())), Err(Error::Conflict));
    assert_eq!(fs::read_to_string(file).unwrap(), doc.text);
}

#[test]
fn a18_preserves_unmodified_bytes_and_access_for_each_text_format() {
    for bom in ["", "\u{feff}"] {
        for nl in ["\n", "\r\n"] {
            for end in ["", nl] {
                let p = Project::new();
                let file = p.0.join(FILE);
                let initial = format!("{bom}## 测试{nl}npm start{nl}尾部 🧪{end}");
                fs::write(&file, &initial).unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&file, fs::Permissions::from_mode(0o750)).unwrap();
                }
                let permissions = fs::metadata(&file).unwrap().permissions();
                let s = p.scope("r");
                let doc = s.read(FILE).unwrap();
                let patch = s
                    .propose(FILE, &doc.read_token, "npm start", "npm run dev")
                    .unwrap();
                assert_eq!(patch.diff.context_before, ["## 测试"]);
                assert_eq!(patch.diff.context_after, ["尾部 🧪"]);
                assert_eq!(patch.diff.new_final_newline, !end.is_empty());
                let digest = s
                    .commit(&patch, OP, |id| {
                        assert_ne!(id, patch.identity);
                        Ok(())
                    })
                    .unwrap();
                assert_eq!(
                    fs::read(&file).unwrap(),
                    initial.replace("npm start", "npm run dev").as_bytes()
                );
                assert_eq!(s.read(FILE).unwrap().sha256, digest);
                assert_eq!(digest, patch.after);
                assert_eq!(fs::metadata(file).unwrap().permissions(), permissions);
            }
        }
    }
}

#[test]
fn a21_lock_and_permission_changes_preserve_the_original() {
    let p = Project::new();
    let file = p.0.join(FILE);
    let s = p.scope("r");
    let doc = s.read(FILE).unwrap();
    let patch = s
        .propose(FILE, &doc.read_token, "npm start", "npm run dev")
        .unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&file)
        .unwrap();
    held.try_lock().unwrap();
    assert!(s.commit(&patch, OP, |_| panic!("locked")).is_err());
    drop(held);
    let original = fs::metadata(&file).unwrap().permissions();
    let mut permissions = original.clone();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions).unwrap();
    let result = s.commit(&patch, OP, |_| panic!("read only"));
    fs::set_permissions(&file, original).unwrap();
    assert_eq!(result, Err(Error::Denied));
    assert_eq!(s.read(FILE).unwrap().read_token, doc.read_token);
    assert_eq!(fs::read_dir(&p.0).unwrap().count(), 1);
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn a21_unreproducible_metadata_is_never_silently_dropped() {
    let p = Project::new();
    let file = p.0.join(FILE);
    #[cfg(windows)]
    fs::write(p.0.join("README.md:example"), "test").unwrap();
    #[cfg(target_os = "macos")]
    assert!(
        std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "test.xiuer", "test"])
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let s = p.scope("r");
    let doc = s.read(FILE).unwrap();
    let patch = s
        .propose(FILE, &doc.read_token, "npm start", "npm run dev")
        .unwrap();
    assert_eq!(
        s.commit(&patch, OP, |_| panic!("metadata")),
        Err(Error::Review)
    );
    assert_eq!(fs::read_to_string(file).unwrap(), doc.text);
}
