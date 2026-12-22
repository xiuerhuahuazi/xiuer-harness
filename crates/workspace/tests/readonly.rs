use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
use xiuer_workspace::{Error, Scope, selection, validate};

struct TestFolder {
    base: PathBuf,
    root: PathBuf,
    private: PathBuf,
}
impl TestFolder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "xiuer-ro-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let root = base.join("project");
        let private = base.join("application");
        for path in [&base, &root, &private] {
            fs::create_dir(path).unwrap();
        }
        Self {
            base,
            root,
            private,
        }
    }
    fn scope(&self) -> Scope {
        let (path, id) = selection(&self.root, &self.private).unwrap();
        Scope::new(&path, &id, "workspace", "run").unwrap()
    }
}
impl Drop for TestFolder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.base).unwrap();
    }
}
fn list(scope: &Scope, path: &str) -> Vec<String> {
    scope
        .list(path, &AtomicBool::new(false))
        .unwrap()
        .entries
        .into_iter()
        .map(|e| e.name)
        .collect()
}

#[test]
fn list_filters_before_stable_limit_and_cancels() {
    let t = TestFolder::new();
    let scope = t.scope();
    for i in (0..201).rev() {
        fs::write(t.root.join(format!("{i:03}")), "ok").unwrap();
    }
    for name in [
        ".git",
        ".enV",
        ".AWS",
        "auth.JSON",
        ".pi",
        ".Ssh",
        ".codex",
        "node_Modules",
    ] {
        fs::create_dir(t.root.join(name)).unwrap();
    }
    for _ in 0..2 {
        let page = scope.list(".", &AtomicBool::new(false)).unwrap();
        assert!(page.truncated);
        assert_eq!(page.entries.len(), 200);
        for (i, e) in page.entries.iter().enumerate() {
            assert_eq!(e.name, format!("{i:03}"));
            assert_eq!(e.kind, "file");
        }
    }
    fs::remove_file(t.root.join("200")).unwrap();
    assert!(!scope.list(".", &AtomicBool::new(false)).unwrap().truncated);
    assert_eq!(
        scope.list(".", &AtomicBool::new(true)).unwrap_err(),
        Error::Cancelled
    );
}

#[test]
fn single_level_and_nested_deny_list() {
    let t = TestFolder::new();
    let dir = t.root.join("docs");
    fs::create_dir(&dir).unwrap();
    let scope = t.scope();
    assert!(list(&scope, "docs").is_empty());
    fs::write(dir.join("说明.txt"), "hello").unwrap();
    for name in [
        ".Env.LOCAL",
        ".NpmRc",
        "AUTH.json",
        "Credentials-old",
        "Id_rsa.pub",
        "id_ED25519",
        "a.PEM",
        "b.Key",
        "c.pFx",
        "scratch.tmp",
        "new.pending",
        ".#hidden",
        "temp~",
        "~$temp",
        "a.swp",
    ] {
        fs::write(dir.join(name), "forbidden").unwrap();
        assert_eq!(
            scope.read(&format!("docs/{name}")).unwrap_err(),
            Error::Denied
        );
    }
    assert_eq!(list(&scope, "."), ["docs"]);
    assert_eq!(list(&scope, "docs"), ["说明.txt"]);
    assert_eq!(scope.read("docs/说明.txt").unwrap().text, "hello");
    assert!(scope.read("DOCS/说明.txt").is_err());
}

#[test]
fn utf8_bom_raw_hash_and_limits() {
    let t = TestFolder::new();
    let scope = t.scope();
    let file = t.root.join("text");
    fs::write(&file, b"abc").unwrap();
    let initial = scope.read("text").unwrap();
    assert_eq!(
        initial.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    fs::write(&file, b"\xef\xbb\xbfabc").unwrap();
    let bom = scope.read("text").unwrap();
    assert_eq!(bom.text, initial.text);
    assert_ne!(initial.sha256, bom.sha256);
    for bytes in [&b"a\0b"[..], b"\xff\xfe", b"\x01xy"] {
        fs::write(&file, bytes).unwrap();
        assert_eq!(scope.read("text").unwrap_err(), Error::NotText);
    }
    fs::write(&file, vec![b'x'; 131072]).unwrap();
    assert_eq!(scope.read("text").unwrap().text.len(), 131072);
    fs::write(&file, vec![b'x'; 131073]).unwrap();
    assert_eq!(scope.read("text").unwrap_err(), Error::TooLarge);
}

#[test]
fn invalid_names_are_rejected_before_file_access() {
    for path in [
        "",
        "../project2/a",
        "a//b",
        "a/./b",
        "foo/",
        "/a",
        "C:/a",
        r"\\server\a",
        r"a\b",
        "foo:bar",
        "a. ",
        "b.",
        "com1",
        "LPT¹.ext",
        "aux.txt",
        "Nul .txt",
        "conOUT$",
        "a\0b",
        "a/.env/a",
        "a/.git/b",
        "a/.ssh/b",
        "a/.AWS/b",
        "a/.Pi/b",
        "node_modules/a",
        "foo/.codex/a",
    ] {
        for list in [true, false] {
            assert!(validate(path, list).is_err(), "{path}");
        }
    }
    assert!(validate(".", true).is_ok());
    assert!(validate(".", false).is_err());
}

fn link_directory(target: &std::path::Path, link: &std::path::Path) {
    #[cfg(unix)]
    let output = std::process::Command::new("ln")
        .arg("-s")
        .arg(target)
        .arg(link)
        .output();
    #[cfg(windows)]
    let output = std::process::Command::new("cmd.exe")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output();
    assert!(output.unwrap().status.success());
}

#[test]
fn adjacent_root_links_and_aliases_never_listed_or_read() {
    let t = TestFolder::new();
    let scope = t.scope();
    let adjacent = t.base.join("project2");
    fs::create_dir(&adjacent).unwrap();
    fs::write(adjacent.join("file"), "private").unwrap();
    fs::hard_link(adjacent.join("file"), t.root.join("hard")).unwrap();
    link_directory(&adjacent, &t.root.join("link"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(adjacent.join("file"), t.root.join("alias")).unwrap();
        assert!(scope.read("alias").is_err());
    }
    assert!(list(&scope, ".").is_empty());
    for path in ["hard", "link/file", "../project2/file", "hard:other"] {
        assert!(scope.read(path).is_err());
    }
    assert!(scope.list("link", &AtomicBool::new(false)).is_err());
    assert!(selection(&t.root.join("link"), &t.private).is_err());
}

#[test]
fn a11_a12_a_link_to_the_original_directory_cannot_reuse_a_preview() {
    let t = TestFolder::new();
    let scope = t.scope();
    let docs = t.root.join("docs");
    let adjacent = t.base.join("project2");
    let path = "docs/file";
    fs::create_dir(&docs).unwrap();
    fs::write(t.root.join(path), "original").unwrap();
    let token = scope.read(path).unwrap().read_token;
    let patch = scope.propose(path, &token, "original", "changed").unwrap();
    let operation = "0123456789abcdef0123456789abcdef";

    // Even the parent and file identities match. The route back now crosses a link.
    fs::rename(&docs, &adjacent).unwrap();
    link_directory(&adjacent, &docs);
    assert_eq!(fs::read_to_string(t.root.join(path)).unwrap(), "original");
    assert!(list(&scope, ".").is_empty());
    assert!(scope.list("docs", &AtomicBool::new(false)).is_err());
    assert!(scope.read(path).is_err());
    assert!(scope.propose(path, &token, "original", "changed").is_err());
    assert_eq!(
        scope.commit(&patch, operation, |_| panic!("staged")),
        Err(Error::Conflict)
    );
    assert_eq!(fs::read_dir(&adjacent).unwrap().count(), 1);
    assert_eq!(
        fs::read_to_string(adjacent.join("file")).unwrap(),
        "original"
    );
}

#[test]
fn root_and_file_replacement_invalidate_access_even_with_identical_content() {
    let t = TestFolder::new();
    let scope = t.scope();
    let file = t.root.join("file");
    fs::write(&file, "one").unwrap();
    let token = scope.read("file").unwrap().read_token;
    scope.check_token("file", &token).unwrap();
    assert!(t.scope().check_token("file", &token).is_err());
    fs::write(&file, "two").unwrap();
    assert!(scope.check_token("file", &token).is_err());
    fs::rename(&file, t.root.join("old")).unwrap();
    fs::write(&file, "one").unwrap();
    assert!(scope.check_token("file", &token).is_err());
    fs::rename(&t.root, t.base.join("moved")).unwrap();
    fs::create_dir(&t.root).unwrap();
    fs::write(&file, "replacement").unwrap();
    assert_eq!(scope.read("file").unwrap_err(), Error::Conflict);
    assert_eq!(
        scope.list(".", &AtomicBool::new(false)).unwrap_err(),
        Error::Conflict
    );
}

#[test]
fn private_data_temp_root_and_sensitive_ancestors_cannot_be_granted() {
    let t = TestFolder::new();
    let sub = t.private.join("history");
    let hidden = t.root.join(".Git/data");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&hidden).unwrap();
    for p in [&t.base, &t.private, &sub, &hidden, &std::env::temp_dir()] {
        assert!(selection(p, &t.private).is_err());
    }
}

#[cfg(windows)]
#[test]
fn alternate_streams_cannot_be_addressed_as_files() {
    let t = TestFolder::new();
    fs::write(t.root.join("note.txt"), "visible").unwrap();
    fs::write(t.root.join("note.txt:extra"), "hidden").unwrap();
    let scope = t.scope();
    assert_eq!(list(&scope, "."), ["note.txt"]);
    assert_eq!(scope.read("note.txt").unwrap().text, "visible");
    for name in ["note.txt:extra", "note.txt:extra:$DATA", "note.txt::$DATA"] {
        assert_eq!(scope.read(name).unwrap_err(), Error::InvalidPath);
    }
}
