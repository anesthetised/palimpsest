use std::process::{Command, Output};

fn run_in_empty_dir(args: &[&str]) -> Output {
    let cwd = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_palimpsest"))
        .current_dir(cwd.path())
        .args(args)
        .output()
        .unwrap();
    assert!(cwd.path().read_dir().unwrap().next().is_none());
    output
}

#[test]
fn skill_prints_exact_markdown_without_touching_a_store() {
    for args in [&["skill"][..], &["--store", "unused", "skill"]] {
        let output = run_in_empty_dir(args);
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout.as_slice(),
            include_bytes!("../skills/palimpsest/SKILL.md")
        );
    }
}

#[test]
fn store_commands_require_an_explicit_path() {
    for command in ["init", "mcp", "observe", "discover"] {
        let output = run_in_empty_dir(&[command]);
        assert_eq!(output.status.code(), Some(2), "{command}: {output:?}");
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("--store"));
    }
}

#[test]
fn subcommand_help_distinguishes_store_requirements() {
    for (name, needs_store) in [("recall", true), ("skill", false)] {
        let output = run_in_empty_dir(&[name, "--help"]);
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).contains("--store"),
            needs_store
        );
    }
}
