use std::path::{Path, PathBuf};

/// What a Rojo-style script file becomes in the DataModel.
///
/// Rojo distinguishes script *kinds* by file name, and Rovue stores the same
/// distinction in `meta.yaml` (`ClassName` plus, for plugin scripts,
/// `RunContext`). Keeping the mapping in one place keeps the parser, the
/// sourcemap, the Rojo projection and the importer from drifting apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptKind {
    Module,
    Server,
    Client,
    /// A `Script` whose `RunContext` is `Plugin`: the Studio plugin entry point.
    Plugin,
}

impl ScriptKind {
    pub fn class_name(self) -> &'static str {
        match self {
            ScriptKind::Module => "ModuleScript",
            ScriptKind::Client => "LocalScript",
            ScriptKind::Server | ScriptKind::Plugin => "Script",
        }
    }

    /// The `RunContext` value the class alone cannot express.
    pub fn run_context(self) -> Option<&'static str> {
        match self {
            ScriptKind::Plugin => Some("Plugin"),
            _ => None,
        }
    }
}

/// The `init.*` names Rojo accepts, in the order Rovue resolves them.
///
/// A correct project has one; a directory with several is resolved
/// deterministically rather than reported, because the first one wins in Rojo
/// too and a warning would fire on every build.
pub const INIT_SCRIPT_NAMES: [&str; 8] = [
    "init.luau",
    "init.lua",
    "init.server.luau",
    "init.server.lua",
    "init.client.luau",
    "init.client.lua",
    "init.plugin.luau",
    "init.plugin.lua",
];

/// The kind an `init.*` file gives the directory holding it.
pub fn init_script_kind(file_name: &str) -> Option<ScriptKind> {
    match file_name {
        "init.luau" | "init.lua" => Some(ScriptKind::Module),
        "init.server.luau" | "init.server.lua" => Some(ScriptKind::Server),
        "init.client.luau" | "init.client.lua" => Some(ScriptKind::Client),
        "init.plugin.luau" | "init.plugin.lua" => Some(ScriptKind::Plugin),
        _ => None,
    }
}

/// A script file that is its own instance: `Foo.server.luau` is `Foo`, a
/// `Script`; `Foo.luau` is a `ModuleScript`.
pub fn sibling_script(file_name: &str) -> Option<(&str, ScriptKind)> {
    // `init` is handled by [`init_script_kind`]; `init.luau` must not become an
    // instance called `init`.
    if init_script_kind(file_name).is_some() {
        return None;
    }

    for (suffix, kind) in [
        (".server.luau", ScriptKind::Server),
        (".server.lua", ScriptKind::Server),
        (".client.luau", ScriptKind::Client),
        (".client.lua", ScriptKind::Client),
        (".plugin.luau", ScriptKind::Plugin),
        (".plugin.lua", ScriptKind::Plugin),
        (".luau", ScriptKind::Module),
        (".lua", ScriptKind::Module),
    ] {
        if let Some(stem) = file_name.strip_suffix(suffix) {
            if !stem.is_empty() {
                return Some((stem, kind));
            }
        }
    }
    None
}

/// The script that defines `dir`, if it has one.
pub fn find_init_script(dir: &Path) -> Option<(PathBuf, ScriptKind)> {
    INIT_SCRIPT_NAMES.iter().find_map(|name| {
        let path = dir.join(name);
        path.is_file()
            .then(|| (path, init_script_kind(name).expect("known init name")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rojo_init_name_is_recognised() {
        assert_eq!(init_script_kind("init.luau"), Some(ScriptKind::Module));
        assert_eq!(init_script_kind("init.lua"), Some(ScriptKind::Module));
        assert_eq!(
            init_script_kind("init.server.luau"),
            Some(ScriptKind::Server)
        );
        assert_eq!(
            init_script_kind("init.client.lua"),
            Some(ScriptKind::Client)
        );
        assert_eq!(
            init_script_kind("init.plugin.luau"),
            Some(ScriptKind::Plugin)
        );
        assert_eq!(init_script_kind("init.csv"), None);
    }

    #[test]
    fn a_plugin_script_is_a_script_with_the_plugin_context() {
        let kind = ScriptKind::Plugin;
        assert_eq!(kind.class_name(), "Script");
        assert_eq!(kind.run_context(), Some("Plugin"));
        assert_eq!(ScriptKind::Server.run_context(), None);
    }

    #[test]
    fn sibling_scripts_strip_their_kind_suffix() {
        assert_eq!(
            sibling_script("Main.server.luau"),
            Some(("Main", ScriptKind::Server))
        );
        assert_eq!(
            sibling_script("Hud.client.lua"),
            Some(("Hud", ScriptKind::Client))
        );
        assert_eq!(
            sibling_script("Plugin.plugin.luau"),
            Some(("Plugin", ScriptKind::Plugin))
        );
        assert_eq!(
            sibling_script("Shared.luau"),
            Some(("Shared", ScriptKind::Module))
        );
        assert_eq!(sibling_script("init.server.luau"), None);
        assert_eq!(sibling_script("data.bin"), None);
    }
}
