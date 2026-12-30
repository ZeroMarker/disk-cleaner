# disk-cleaner 清理策略文档

## 目录

- [目录扫描策略](#目录扫描策略)
- [缓存清理策略](#缓存清理策略)
- [安全等级说明](#安全等级说明)
- [各工具详细策略](#各工具详细策略)
- [使用建议](#使用建议)

---

## 目录扫描策略

`dclean clean --dry-run`（以及无参数运行时的默认预览）递归扫描指定目录，识别以下类型的垃圾文件：

### 识别规则

| 类别 | 匹配方式 | 目标 |
|------|----------|------|
| cache/build | 目录名精确匹配 | `node_modules`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.gradle`（不含用户主目录下的 `~/.gradle`）；`target` 仅在父目录有 `Cargo.toml` 时匹配 |
| system | 文件名精确匹配 | `.DS_Store`, `Thumbs.db`, `desktop.ini` |
| temp/log | 使用 `--include-files` 时按扩展名匹配 | `*.tmp`, `*.temp`, `*.swp`, `*.swo`, `*.bak`, `*.log` |

扫描根目录本身不会列入删除清单。`clean` 会保护 `~/.gradle`、`GRADLE_USER_HOME` 及其内容，也会避免递归删除包含这些目录的上级目录。直接删除文件或缓存目录前会复核目标身份，发现同名替换时跳过并报错。检查与删除是两个独立操作，请避免在清理期间修改目录。

默认不匹配通用 `.cache`、`.npm`、`.yarn`、`build` 或 `dist` 目录。预览和 `clean` 在执行任何删除前都会展示全部完整路径。扫描遇到无法检查或计算大小的路径时会返回错误，`clean` 不会继续执行。

`clean --dry-run` 不会删除文件。执行 `clean` 时只有输入 `y` 才会开始清理，直接回车或输入其他内容会取消。确认后若扫描根目录被替换，或待删除路径的父目录变成符号链接，清理会取消或跳过，并返回非零状态。

### 排序规则

结果按文件逻辑大小降序排列。该数字是内容大小估计值，不等于实际释放的磁盘空间。删除部分失败时命令返回非零状态；已成功删除的项目不会回滚。

---

## 缓存清理策略

单次缓存路径查询默认限时 10 秒，单次原生清理命令默认限时 300 秒。可分别通过 `DCLEAN_LOOKUP_TIMEOUT_SECS` 和 `DCLEAN_CLEAN_TIMEOUT_SECS` 设置正整数秒数。超时会终止直接启动的进程并报错，工具已经执行的操作不会回滚，后代进程可能继续运行。

`dclean cache` 扫描各包管理工具的缓存目录，支持两种模式：

| 模式 | 命令 | 行为 |
|------|------|------|
| 预览 | `cache --dry-run` | 检查原生命令是否可用，展示计划操作，不执行删除；若已发现的缓存无法安全清理，返回非零状态 |
| 执行 | `cache` | 展示后需用户确认 `y/N`，确认后执行清理 |

### 默认扫描范围

不指定 `--tool` 时，检查以下 28 个工具（`journalctl` 删除的是系统日志而非缓存，须显式用 `--tool journalctl` 指定）：

```
uv, npm, pnpm, yarn, bun, deno, cargo, go, pip, poetry, conda, pdm,
gem, composer, maven, gradle, hex, pub, nuget, apt, snap,
brew, mise, pacman, dnf, zypper, winget, vcpkg
```

### 清理方式

有原生清理命令的工具只使用该命令；命令不可用或执行失败时跳过该工具，并返回错误，不会改为删除目录。仅无原生命令的工具使用目录删除：

- **原生命令**：工具自行管理缓存清理，具体范围以工具行为为准
- **目录删除**：直接删除缓存目录，下次使用时自动重建

原生命令可能清理该工具管理的其他缓存，也可能保留部分扫描到的内容。预览大小代表匹配路径的文件逻辑大小；目录删除的执行结果使用扫描前大小，原生命令的执行结果使用命令前后匹配路径的大小差。两者都不是实际释放的磁盘空间。若部分工具清理成功而其他工具失败，命令返回非零状态，已成功的操作不会回滚。

### 路径安全校验

扫描和实际删除前都会校验路径。目录清理和直接删除缓存目录时，会从扫描阶段已打开的目录句柄执行相对路径删除。以下路径会被跳过：

- 根目录、用户主目录以及 `/etc`、`/usr`、`/var` 等系统关键目录
- 不存在、不是目录或任一路径组件为符号链接的路径
- 与工具预期目录形态不匹配的路径，例如把 WinGet `Packages` 当成缓存
- 直接删除的缓存目录与当前工具配置的完整路径不一致的路径
- 层级过浅、可能代表磁盘或应用数据根目录的路径

实际删除前会再次校验路径。如果扫描不完整或发现不安全的缓存路径，命令会在执行清理前返回错误。原生命令仍按工具自身的规则清理缓存，其操作范围可能超出扫描时展示的路径。

---

## 安全等级说明

| 等级 | 说明 | 工具 |
|------|------|------|
| **安全** | 缓存可随时重建，删除后下次使用自动下载 | npm, pnpm, yarn, bun, cargo, go, pip, poetry, conda, pdm, gem, composer, maven, gradle, hex, pub, nuget, uv, brew, apt, dnf, zypper, pacman, snap, winget, vcpkg |
| **谨慎** | 删除后需重新下载工具或耗时较长 | mise, journalctl, deno |

Docker 和 Flatpak 不自动清理，需使用各自工具手动管理。

---

## 各工具详细策略

### Node.js 生态

| 工具 | 缓存路径 | 清理命令 | 说明 |
|------|----------|----------|------|
| npm | `~/.npm` | `npm cache clean --force` | 包下载缓存 |
| pnpm | `$XDG_DATA_HOME/pnpm/store`（未设置时 `~/.local/share/pnpm/store`） | `pnpm store prune` | 内容寻址存储，清理未引用包 |
| yarn | `$XDG_CACHE_HOME/yarn` 或 `~/.yarn/berry/cache` | `yarn cache clean` | 未设置 `XDG_CACHE_HOME` 时第一项回退到 `~/.cache/yarn` |
| bun | `$BUN_INSTALL/install/cache`（未设置时 `~/.bun/install/cache`） | `bun pm cache rm` | Bun 包缓存 |
| deno | `~/.cache/deno` | `deno clean` | TypeScript/JS 编译缓存和远程模块缓存 |

### Python 生态

| 工具 | 缓存路径 | 清理命令 | 说明 |
|------|----------|----------|------|
| pip | `~/.cache/pip` | `pip cache purge` | wheel 和源码包缓存 |
| poetry | `~/.cache/pypoetry` | `poetry cache clear --all .` | Poetry 包缓存 |
| conda | `~/.conda/pkgs` | `conda clean --all -y` | Conda 包缓存，环境不受影响 |
| pdm | `~/.cache/pdm` | `pdm cache clear` | PDM 包缓存 |
| uv | `~/.cache/uv` | `uv cache clean` | uv 工具缓存 |

### 编译型语言

| 工具 | 缓存路径 | 清理命令 | 说明 |
|------|----------|----------|------|
| cargo | `$CARGO_HOME/{registry,git}` | 目录删除 | 未设置时回退到 `~/.cargo` |
| go | `$GOCACHE`, `$GOMODCACHE` | `go clean -cache -modcache` | 优先读取环境变量和 `go env` |
| maven | `$MAVEN_REPO_LOCAL` 或 `~/.m2/repository` | 目录删除 | Maven 本地依赖仓库 |
| gradle | `$GRADLE_USER_HOME/caches` 或 `~/.gradle/caches` | 目录删除 | Gradle 构建缓存 |
| vcpkg | `$VCPKG_ROOT/{buildtrees,downloads,packages}` | 目录删除 | 未设置时使用 `/usr/local/share/vcpkg`；不删除安装本体 |

### 其他语言

| 工具 | 缓存路径 | 清理命令 | 说明 |
|------|----------|----------|------|
| gem | `$GEM_HOME/cache`（回退到 `gem env home`，再回退到 `~/.gem/cache`） | 目录删除 | Ruby 下载包缓存 |
| composer | `~/.cache/composer` | `composer clear-cache` | PHP Composer 包缓存 |
| hex | `$HEX_HOME/packages` | 目录删除 | 未设置时回退到 `~/.hex/packages` |
| pub | `$PUB_CACHE` | `dart pub cache clean --force` | 未设置时回退到 `~/.pub-cache` |
| nuget | `$NUGET_PACKAGES` | `dotnet nuget locals all --clear` | 未设置时回退到 `~/.nuget/packages` |

### 系统包管理器

| 工具 | 缓存路径 | 清理命令 | 说明 |
|------|----------|----------|------|
| apt | `/var/cache/apt/archives` | `apt-get clean` | deb 包缓存；不把 apt lists 计入可回收空间 |
| dnf | `/var/cache/dnf` | `dnf clean all` | RPM 包缓存 |
| pacman | `/var/cache/pacman/pkg` | 目录删除 | Arch Linux 包缓存 |
| zypper | `/var/cache/zypp` | `zypper clean` | openSUSE 包缓存 |
| snap | `/var/lib/snapd/cache` | 目录删除 | Snap 缓存 |
| flatpak | 不进行目录扫描 | 不自动清理 | 未使用运行时不是缓存目录，避免错误估算 |
| brew | `brew --cache` 返回的目录 | `brew cleanup --prune=all` | Homebrew 下载缓存 |
| winget | `%LOCALAPPDATA%/Temp/WinGet` | 目录删除 | WinGet 临时下载缓存；不删除便携包安装目录 |

### 运行时与容器

| 工具 | 缓存路径 | 清理命令 | 说明 |
|------|----------|----------|------|
| mise | `~/.cache/mise` | `mise cache clear` | 仅清理下载缓存，已安装工具不受影响 |
| docker | 不进行目录扫描 | 不自动清理 | 数据根目录含运行中数据，不能作为可回收空间估算 |

### 日志

| 工具 | 缓存路径 | 清理命令 | 说明 |
|------|----------|----------|------|
| journalctl | `/var/log/journal` | `journalctl --vacuum-time=3d` | 保留最近 3 天日志，需 sudo 权限；会删除日志而非缓存，仅在显式 `--tool journalctl` 时处理 |

---

## 使用建议

### 日常维护

```bash
# 每周预览一次，了解缓存占用
dclean cache --dry-run

# 清理安全类缓存（可随时重建）
dclean cache --tool npm
dclean cache --tool pip
dclean cache --tool cargo
```

### 磁盘空间紧张时

```bash
# 1. 先看最大的缓存
dclean cache --dry-run

# 2. 清理占用最大的工具
dclean cache --tool pip
dclean cache --tool apt
dclean cache --tool npm

# 3. 清理日志（需 sudo）
sudo journalctl --vacuum-time=3d
```

### 项目目录清理

```bash
# 预览项目目录中的 node_modules、target 等
dclean clean --path ~/projects --dry-run

# 确认清理
dclean clean --path ~/projects

# 需要检查临时、交换、备份或日志文件时，显式加入 --include-files
dclean clean --path ~/projects --include-files --dry-run
```

### Docker 清理

```bash
# 先查看 Docker 自己计算的空间，再使用原生命令清理
docker system df
docker image prune          # 清理悬空镜像
docker system prune         # 清理未使用的容器、网络、镜像
docker system prune --volumes  # 包括卷（谨慎）
```

### 注意事项

1. **首次运行建议使用 `--dry-run`**：确认清理范围后再执行
2. **cargo/pip 等缓存删除后**：首次编译/安装会重新下载，耗时较长
3. **mise 仅清理下载缓存**：已安装的工具版本不受影响
4. **Docker 不纳入自动目录清理**：使用 `docker system df/prune`，避免把数据根目录误算为可回收空间
5. **系统包管理器缓存**（apt/dnf/pacman）：删除后不影响已安装的软件

### 扫描性能基准

在 Linux 或 macOS 的仓库根目录执行 `scripts/benchmark-scan.sh 10000`。脚本会构建 release 版本、生成临时测试目录、计时一次扫描并清理测试目录。比较不同版本时应使用相同的文件数量和机器；该计时不纳入 CI。

---

## License

MIT
