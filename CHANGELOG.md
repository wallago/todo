# Changelog

## 0.2.2 - 2026-12-15

### 🚀 Features

- *(web)* Slide pages on swipe, pull down to sync  by @wallago
- *(web)* Star topics to list them first  by @wallago

### 🐛 Bug Fixes

- *(web)* Start the topic empty and pick it from a list  by @wallago


**Full Changelog**: https://github.com/wallago/todo/compare/v0.2.1...v0.2.2

## 0.2.1 - 2026-12-08

### 🐛 Bug Fixes

- *(nix)* Set ANDROID_SDK_ROOT in the Android shell  by @wallago in [#54](https://github.com/wallago/todo/pull/54)


**Full Changelog**: https://github.com/wallago/todo/compare/v0.2.0...v0.2.1

## 0.2.0 - 2026-12-08

### 🚀 Features

- *(web)* [**breaking**] Switch the web app from a PWA to a Tauri app  by @wallago in [#52](https://github.com/wallago/todo/pull/52)
- *(web)* Add a History page counting todos done per day  by @wallago in [#47](https://github.com/wallago/todo/pull/47)
- *(web)* Bottom bar for the main pages, gear drawer for the rest  by @wallago in [#46](https://github.com/wallago/todo/pull/46)
- *(web)* Count todos done today on the Due page and list them  by @wallago in [#45](https://github.com/wallago/todo/pull/45)
- *(web)* Show todos due after this week under Later on the Due page  by @wallago in [#42](https://github.com/wallago/todo/pull/42)
- *(tui)* Bold due dates, orange today, blue this week  by @wallago in [#26](https://github.com/wallago/todo/pull/26)
- *(server)* Tag todos added over MCP with #claude  by @wallago in [#25](https://github.com/wallago/todo/pull/25)
- *(tui)* Colour due dates by how close they are  by @wallago in [#24](https://github.com/wallago/todo/pull/24)
- *(server)* Built-in OAuth so claude.ai can add /mcp as a connector  by @wallago in [#20](https://github.com/wallago/todo/pull/20)
- *(tui)* Dashboard page, and manager todos sorted by status and due date  by @wallago in [#23](https://github.com/wallago/todo/pull/23)
- *(tui)* Show when each note is next due in the note picker  by @wallago in [#22](https://github.com/wallago/todo/pull/22)
- *(server)* /api/agenda for today and overdue todos, read-only token  by @wallago in [#14](https://github.com/wallago/todo/pull/14)
- *(tui)* Non-blocking server calls, spinner while loading, 30 s auto-refresh  by @wallago in [#18](https://github.com/wallago/todo/pull/18)
- *(tui)* Pick tags in the add/edit form  by @wallago in [#19](https://github.com/wallago/todo/pull/19)
- *(server)* Reload the vault when it changes on disk  by @wallago in [#17](https://github.com/wallago/todo/pull/17)
- *(tui)* Box each form field, accent border when focused by @claude
- *(tui)* Form for add and edit with priority, due and status by @claude
- *(tui)* Add, change and delete todos, create notes by @claude
- *(tui)* Refuse movement keys set twice or already used by @claude
- *(tui)* Configurable movement keys, enter toggles done by @claude
- *(tui)* Manager, stats and about pages, fuzzy note picker by @claude
- *(tui)* Show notes and their todos from the server by @claude
- *(tui)* Init it by @wallago
- *(server)* Bearer token on /api and /mcp by @claude
- *(server)* List notes and filter todos by note by @claude
- *(server)* Add a todo to a chosen note by @claude
- *(server)* Serve MCP at /mcp, inside the server by @claude
- *(client)* Request functions for every route by @claude
- *(server)* Add, update, complete and delete todos by @claude
- *(server)* App state with the store and GET /api/todos by @claude
- *(server)* Add vault in config file by @wallago
- *(store)* Load the vault and write todos back safely by @claude
- *(md)* Read, add, update and write todos in Obsidian notes by @claude
- *(core)* Add Todo model mapped to Obsidian Tasks format by @claude

### 🐛 Bug Fixes

- *(web)* Let a due date be cleared from the edit form  by @wallago in [#43](https://github.com/wallago/todo/pull/43)
- *(config)* Allow alias for underscored names by @wallago
- *(nix)* Rename home module by @wallago
- *(client)* Support https, show error causes in the tui by @claude in [#11](https://github.com/wallago/todo/pull/11)
- *(server/config/mcp)* Change parsing params by @wallago
- *(mcp)* Spell nullable tool fields as anyOf by @claude
- *(server/mcp)* Info update by @wallago
- *(nix)* Nixos module wrong indent by @wallago
- *(server)* Update version test for the todo-server rename by @claude
- *(server)* Make it compile by @wallago
- *(server)* Make the server build and run by @claude

### 🚜 Refactor

- App  by @wallago in [#33](https://github.com/wallago/todo/pull/33)
- *(server/agenda)* Remove unused text format  by @wallago in [#21](https://github.com/wallago/todo/pull/21)
- *(tui)* Split config into server and keys files by @claude
- *(nix/nixos-module)* Rename idiomatically by @wallago
- *(nix)* Remove home module for now by @wallago
- Remove comments about Todo model mapping by @wallago

### 🎨 Styling

- *(server)* Rustfmt by @claude

### 🧪 Testing

- *(web)* Expect "Nothing due." after clearing a due date  by @wallago in [#44](https://github.com/wallago/todo/pull/44)
- *(store)* Show the new id given to a copied task by @claude
- Add sample Obsidian todo note for fixtures by @claude

### ⚙️ Miscellaneous Tasks

- *(nix/package)* Make crate name as arg by @wallago
- *(nix/hm-module)* Rename packages to programs by @wallago
- *(nix)* Rename modules by @wallago
- *(nix)* Initialiase hm and nixos modules for server and tui  by @wallago in [#15](https://github.com/wallago/todo/pull/15)
- Merge pull request #12 from wallago/claude/project-thread-hl66bs by @wallago in [#12](https://github.com/wallago/todo/pull/12)
- *(gitignore)* Add dev extension by @wallago
- Update Cargo.lock for todo-tui deps by @claude
- Merge pull request #10 from wallago/claude/project-thread-80snky by @wallago in [#10](https://github.com/wallago/todo/pull/10)
- Merge pull request #9 from wallago/claude/project-thread-0flt7o by @wallago in [#9](https://github.com/wallago/todo/pull/9)
- *(nix/package)* Add a version and a name by @wallago
- Merge pull request #8 from wallago/claude/project-thread-f6nwqv by @wallago in [#8](https://github.com/wallago/todo/pull/8)
- *(just)* Add mcp-inspect recipe by @claude
- *(server/http)* Make host as var env by @wallago
- *(nix)* Fix modules call by @wallago
- *(nix)* Fix module call by @wallago
- *(nix)* Add module and package by @wallago
- Merge pull request #6 from wallago/claude/project-thread-hims7n by @wallago in [#6](https://github.com/wallago/todo/pull/6)
- Merge pull request #5 from wallago/claude/project-thread-hims7n by @wallago in [#5](https://github.com/wallago/todo/pull/5)
- Merge pull request #4 from wallago/claude/project-thread-hims7n by @wallago in [#4](https://github.com/wallago/todo/pull/4)
- *(server)* Kulala requests for the current routes by @claude
- *(nix)* Fix wrong name in hm module by @wallago
- Update Cargo.lock for tower dev-dependency by @claude
- Merge pull request #3 from wallago/claude/project-thread-r6r36r by @wallago in [#3](https://github.com/wallago/todo/pull/3)
- Merge pull request #2 from wallago/claude/project-thread-r6r36r by @wallago in [#2](https://github.com/wallago/todo/pull/2)
- Init server + tui by @wallago
- Merge pull request #1 from wallago/claude/project-thread-r6r36r by @wallago in [#1](https://github.com/wallago/todo/pull/1)
- Ignore cargo target dir by @claude
- Init by @wallago


## New Contributors
* @wallago made their first contribution in [#53](https://github.com/wallago/todo/pull/53)
* @claude made their first contribution

<!-- generated by git-cliff -->
