# install scripts

Build the Rovue CLI and run optional install steps.

## Run

Linux / macOS / WSL:

    bash scripts/install.sh

Windows (cmd.exe):

    scripts\install.bat

On a fresh clone the shell script may not carry the executable bit; `chmod +x
scripts/install.sh` once, or simply call it through `bash` as shown above.

Both scripts resolve the repo root from their own location, so they work from
any directory, and both print exactly the same thing.

## What it does

1. Builds the Rust CLI in release mode (unless --skip-build).
2. Offers seven optional steps, each confirmed with a y/n prompt:
   - install the cli on PATH: copy the binary to a user-writable bin directory.
   - build the roblox studio plugin: build build/rovue-roblox-plugin.rbxm.
   - install the roblox studio plugin: copy the model into the Roblox Studio plugins folder.
   - build the vs code extension: build build/rovue-vscode-<version>.vsix.
   - install the vs code extension: install the .vsix into VS Code.
   - build the neovim plugin: stage build/rovue.nvim.
   - install the neovim plugin: copy it into the Neovim site pack directory.

   Every artifact the scripts produce is written under build/.
3. Prints the `next` block with the commands to run afterwards.

The output of cargo, npm, vsce and the VS Code CLI is captured, never printed
inline. It is shown only when a step fails, so the terminal stays readable.

## Flags

- --yes: accept the default (Yes) for every prompt; never block on input.
- --skip-build: skip the cargo build; steps that need the binary fail cleanly.
- --no-pause: do not wait for a key before the window closes.
- --verbose: restore the environment block and print the tool output live.
- --help: print usage and exit 0.

Unknown flags print an error to stderr and exit 2.

## Running it

Opened from a file manager, `install.bat` waits for a key at the end so the
window does not vanish before the report can be read. Run it from an open
console and no pause is needed. Pass `--no-pause` to skip the wait.

When stdin is not a terminal, `set /p` has nothing to read and every prompt
falls back to its default answer. The script says so instead of pretending the
questions were answered. Run it from a terminal for the interactive flow.

## Notes

- No sudo and no shell profile or registry changes are made.
- If the destination bin directory is not on PATH, the script prints a note instead.
- Temporary README.md and LICENSE files created for VSIX packaging are removed afterwards.
- The Neovim plugin is installed under the standard site pack directory
  (`~/.local/share/nvim/site/pack/rovue/start/rovue.nvim`, or
  `%LOCALAPPDATA%\nvim-data\site\pack\rovue\start\rovue.nvim` on Windows). Run
  `:Rovue` or `<leader>re` after restarting Neovim.
- Every path is printed with forward slashes, on every platform, so the two
  scripts render the same lines.
- The VSIX is built with the same steps the release workflow uses, so the local
  artifact and the published one are produced the same way.
