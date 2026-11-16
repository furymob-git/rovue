# Rovue for Neovim

A small, dependency-free Neovim extension for [Rovue](../..). It runs the
`rovue` CLI in the background and gives you a Vim-native explorer. There is no
property panel: you edit `init.luau` and `meta.yaml` directly and Neovim does
the rest.

- Neovim 0.10 or newer.
- The `rovue` CLI on `PATH` (or set `executable`). Version 0.2.0 or newer
  describes the project with `rovue info --project`; older CLIs still open a
  single-root fallback.
- No mandatory Lua dependencies. Telescope and dressing are picked up through
  `vim.ui` when they are installed.

## Install

With `lazy.nvim`:

```lua
{
  dir = "~/src/rovue/editors/nvim",
  name = "rovue",
  config = function()
    require("rovue").setup()
  end,
}
```

From a release, extract the archive into a package directory:

```bash
mkdir -p ~/.local/share/nvim/site/pack/rovue/start
tar -xzf rovue-v0.3.0-nvim.tar.gz \
  -C ~/.local/share/nvim/site/pack/rovue/start
```

Any plugin manager that can load a local directory works. The plugin has no
build step.

## Setup

```lua
require("rovue").setup({
  executable = nil, -- nil: use `rovue` from PATH, or the project's build
  auto_activate = true,
  auto_open = true,
  keymaps = {
    enabled = true,
    toggle_explorer = "<leader>re",
    focus_explorer = "<leader>rE",
    find_instance = "<leader>rf",
    next_instance = "]r",
    prev_instance = "[r",
    cycle_component = "<leader>rc",
    open_init = "<leader>ri",
    open_meta = "<leader>rm",
    build = "<leader>rb",
    check = "<leader>rd",
    push = "<leader>rp",
    pull = "<leader>rP",
    server_menu = "<leader>rs",
    sourcemap = "<leader>rg",
    help = "<leader>r?",
  },
  explorer = {
    layout = "sidebar", -- "sidebar" or "float"
    width = 40,
    movement = "siblings", -- "siblings" or "visible"
    follow = true,
    show_class = true,
    show_storage_hint = true,
    flat_by_default = false,
    wrap = false,
    close_on_open = true,
    close_on_leave = true,
  },
  project = {
    discovery_depth = 2,
    discovery_limit = 1024,
    discovery_ignored = { ".git", "node_modules", "target", "build", "dist", "bin" },
  },
  components = {
    cycle = "<Tab>",
    reverse = "<S-Tab>",
  },
  diagnostics = {
    enabled = true,
    on_save = true,
    debounce = 300,
  },
})
```

Set any keymap to `false` to disable it. Global mappings use `<leader>r*`, so
`<leader>e` stays yours.

## Activation

The plugin activates itself the way the VS Code extension does: a `rovue.yaml`
in the working directory, or in a project below it, turns Rovue on. Opening a
Rovue file from an unrelated Neovim session activates it for that buffer too.
Discovery stops below the first project in a branch and skips hidden, build and
VCS directories. A workspace root with several child projects is shown as a
list of project folders, like the VS Code multi-root explorer.

`auto_activate = false` (or `vim.g.rovue_disable_auto = 1`) keeps the plugin
dormant. Without a project, no `<leader>r*` mappings are installed.

When Neovim starts on an empty buffer, `auto_open = true` opens the explorer.
Starting with a file never steals the editor: the tree is one key away.

## Explorer

`<leader>re` is a single toggle: it opens and focuses the explorer, focuses it
when it is already visible, or collapses it back to the editor when it is
focused. With `explorer.close_on_leave = true` (the default), moving to another
normal window collapses it as well, so the panel never competes with a real
split. Set it to `false` for a persistent NERDTree-style sidebar.

The window starts at the project header and shows the sync roots from
`rovue.yaml`. A sync root without a `meta.yaml` is a technical container: its
children are shown directly under the project, the same way the VS Code
explorer promotes them.

| Key | Action |
|---|---|
| `j` / `k`, `<Down>` / `<Up>` | Next / previous sibling at the current level |
| `h` / `l`, `<Left>` / `<Right>` | Parent / child (collapse or expand, then open a script) |
| `<CR>` | Open `init.luau` (or `init.lua`) or `meta.yaml` |
| `o` | Toggle expansion |
| `gg` / `G` | First / last sibling |
| `<C-d>` / `<C-u>` | Move five entries down / up |
| `a` / `i` | Create an instance / insert a model |
| `r` / `d` / `c` | Rename / delete / duplicate |
| `m` / `x` / `y` / `p` | Move / cut / copy / paste |
| `P` | Paste into a chosen instance |
| `gm` / `gf` | Group as Model / Folder |
| `u` / `e` | Ungroup / export |
| `gy` / `gY` | Copy relative / absolute path |
| `K` | Show details |
| `/` / `f` / `F` | Filter / flat mode / follow the current buffer |
| `R` | Refresh |
| `?` | Help |
| `q` / `<Esc>` | Close (unless a filter is active) |

`j` and `k` stay on one level by default. Set
`explorer.movement = "visible"` to walk every expanded line instead.

In visual mode, `d`, `m`, `y`, `x`, `gm` and `gf` apply to the selected range.

Storage folders keep their real names. If two instances render as `Tower`,
the explorer shows `Tower (Tower-1)` and `Tower (Tower-2)`; the stored
`meta.yaml` keeps the Roblox `Name`.

## Editing components

`<Tab>` and `<S-Tab>` cycle between an instance's components (`init.luau`,
`init.lua`, `meta.yaml`). The mappings are buffer-local and work whenever the
buffer is inside an instance. `]r` and `[r` jump to the next / previous sibling
instance, keeping the same component where possible.

`meta.yaml` is YAML; `init.luau` is Luau. The plugin never rewrites either file
behind your back. Every explorer mutation is delegated to the CLI (`rovue mk`,
`cp`, `mv`, `rm`, `build`), so the file format and validation stay in one place.

### Diagnostics

`rovue check` runs on save of `meta.yaml` or `rovue.yaml`. Findings are mapped
back to the anchor text and set as `vim.diagnostic` entries. `:Rovue check` runs
it immediately and also fills the quickfix list.

## Commands

`:Rovue` with no argument toggles the explorer.

| Command | Description |
|---|---|
| `:Rovue [open\|close\|focus\|refresh\|reveal]` | Explorer window control |
| `:Rovue find` | Pick an instance by name |
| `:Rovue [next\|prev\|cycle\|init\|meta]` | Component navigation |
| `:Rovue [create\|insert\|rename\|delete\|duplicate\|move]` | Instance mutation |
| `:Rovue [copy\|cut\|paste\|group\|ungroup\|export]` | Clipboard, grouping and export |
| `:Rovue [serve\|start\|stop\|restart\|logs]` | Server lifecycle |
| `:Rovue [push\|pull\|sync]` | Sync with Studio (`sync` takes a direction) |
| `:Rovue [build\|check\|sourcemap]` | Build, validate, generate `sourcemap.json` |
| `:Rovue [new\|health\|version\|help]` | Project setup and information |

`sync` accepts `to-studio` or `to-disk`:
`:Rovue sync to-disk`.

## Statusline

The plugin exposes a plain string, so it works with any statusline:

```lua
require("lualine").setup({
  sections = {
    lualine_x = { require("rovue.statusline").component },
  },
})
```

`require("rovue").status()` returns `Rovue <name>` plus `●` while a server started
by this Neovim instance is running.

## Health and tests

```vim
:checkhealth rovue
```

The health check reports the Neovim version, the resolved CLI, the CLI version,
the project, `rovue check` counts, the server port, `luau-lsp` and
`sourcemap.json`.

The unit tests are headless and use only Neovim:

```bash
nvim --headless --clean -u tests/minimal_init.lua -l tests/run.lua
```

The integration tests need a built CLI:

```bash
ROVUE_BIN=target/debug/rovue nvim --headless --clean \
  -u tests/minimal_init.lua -l tests/run_integration.lua
```

On Windows, point `ROVUE_BIN` at `target\debug\rovue.exe`.

See `:help rovue` for the in-editor reference.
