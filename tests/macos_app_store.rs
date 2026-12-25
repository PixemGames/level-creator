#![cfg(all(target_os = "macos", feature = "mac-app-store"))]

use std::process::Command;

#[test]
fn store_build_rejects_mcp_without_starting_a_server() {
    for args in [&["--mcp", "unused.ldtk"][..], &["--mcp-editor"]] {
        let result = Command::new(env!("CARGO_BIN_EXE_level-creator"))
            .args(args)
            .output()
            .unwrap();

        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains("MCP is unavailable in the Mac App Store build.")
        );
    }
}
