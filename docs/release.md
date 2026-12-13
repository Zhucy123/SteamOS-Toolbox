# 离线交接与签名更新

## x86_64 离线交接与完整安装

维护者在 Git 工作树中提交或暂存全部源文件，运行 `bash ci/local-batch.sh --handoff /私有父目录/新的交接目录`。需要 Git、GNU tar、gzip、readelf 和本地批量测试依赖。测试通过后只保存本次验过的 Linux x86_64 压缩包、待签名的 `release.manifest`、`build-info.txt`、`verification.tsv` 和 `SHA256SUMS`。打包时固定时间、属主、权限和顺序，对同一批输入打包两次并比较。脚本不承诺不同编译环境产出相同二进制。请另存测试日志中的跳过项。

在交接目录运行 `sha256sum --strict -c SHA256SUMS`，对照源码提交的 `git rev-parse 'HEAD^{tree}'` 和构建记录中的 `git_tree`，核对运行库版本与目标系统。摘要只能发现文件变化。交接包尚未签名，不要将它当作可信的更新源。正式签名步骤见下节。

**离线完整安装**　先从独立可信渠道取得校验程序和发布者公钥。把经签名的发布目录（`release.manifest`、`release.sig` 和清单指定的归档）复制到本人拥有的 `0700` 目录。目标父目录也要归本人所有、权限 `0700`，目标本身必须不存在。使用普通用户和绝对路径。

```sh
./steamos-toolbox --install-release-feed "$FEED" --public-key "$KEY" --to "$NEW_DIR"
./steamos-toolbox --install-release-feed "$FEED" --public-key "$KEY" --to "$NEW_DIR" --apply
```

第一行在临时目录验证整包，第二行重新核验后原子发布独立副本。保留主程序、管理员辅助程序、旧版和 Clover 入口、文档及许可证。两份程序仅本人可读和执行，辅助程序不获额外权限。不会启动程序、创建系统服务、改动桌面快捷方式或切换托管收据。不同版本可并存，回退时重新使用原目录即可。此入口允许安装旧的已签版本，请自行核对目标版本。如需自动拒绝降级并记录上一版，请使用下方托管桌面升级。

## 离线验证发布包

维护者可先在离线机器上运行 `./steamos-toolbox --prepare-release-manifest ARCHIVE > release.manifest`。命令检查发行包文件名、x86-64 二进制布局和压缩包完整性，再输出待签名的原始字节；不会读取密钥、安装或执行包内程序。签名前仍须独立核对包的构建来源。已有可信 Ed25519 私钥时，在离线环境运行 `openssl pkeyutl -sign -rawin -inkey /私钥路径 -in release.manifest -out release.sig`。只分发压缩包、原样清单和 64 字节签名，不上传私钥。正式签名密钥、公钥分发和后台自动更新尚未启用。

可用 `--check-cached-update CACHE --public-key HEX --to PRIVATE_DIR --current CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE` 检查指定的本地缓存和已选中的桌面程序。缓存和选择目录须为自己所有、权限 `0700` 的绝对规范目录。缓存直接存放发布包和同名加 `.manifest`、`.sig` 后缀的清单与原始签名，最多检查 128 个条目。只认可显式可信公钥、较新版本及兼容发布渠道；若版本号最高的候选损坏或缺件，报错而不悄悄降级。检查不改动缓存或选中的程序，不联网、不后台运行、不安装。

### 可选：启动时离线检查

默认不检查。在初始化托管版本（见下文）后，按需新建 XDG 配置目录下的 `steamos-toolbox/offline-startup-update.json`（默认 `~/.config` 下），文件权限 `0600`。所有路径都填绝对路径，公钥必须是独立确认的 Ed25519 公钥，不要采用随安装包提供的钥匙。

```json
{
  "cache": "/home/user/toolbox-cache",
  "managed_store": "/home/user/toolbox-store",
  "public_key": "替换为64位小写十六进制公钥"
}
```

普通窗口在后台核对已选中的版本，首页显示结果；独立 Clover 设置不检查。可运行 `--check-startup-cache` 检查同一配置而不用打开界面。移走配置文件即关闭。不会联网、下载、替换当前程序或执行候选；缓存与托管目录必须是两个本人拥有的规范绝对目录，权限 0700。检查跟随已经验签的托管版本和回退记录，升级或回滚后无需编辑配置。仍可使用旧的 selection、current_archive、current_manifest、current_signature 四字段代替 managed_store；旧模式升级后仍须更新这三条基线路径，两种模式不能混用。

离线托管版本试验（命令行）：在本人拥有的空白 `0700` 绝对路径下，可用 `--managed-release init ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR` 预检。加 `--apply` 后，工作目录内会保存经过核验的桌面程序、原始签名包和签名元数据，并一次切换记有当前版本与上个版本的记录。后续将 `init` 换成 `upgrade`；无须另填当前版本的三份文件。用 `--managed-release status --public-key HEX --to PRIVATE_DIR` 核验记录；`rollback` 加 `--apply` 可回退一次。旧版本文件会保留，本试验不自动清理。私有记录不是防止同一用户手动降级的机制。该命令不会运行程序、安装管理员助手或联网；启动检查和托管快捷方式可以跟随托管版本。旧流程不受影响。

要使用固定桌面入口，将一份独立核验过的工具箱程序保存在托管目录之外的固定路径，并用该程序运行 `--managed-release shortcut --public-key HEX --to PRIVATE_DIR --apply`；不带 `--apply` 仅预检。生成的「SteamOS 工具箱（托管版）」不会替换原图标，也不会更新这份独立程序。打开时会按当前收据验签并核对即将运行的桌面文件；也可直接运行 `--managed-release launch --public-key HEX --to PRIVATE_DIR`，加 `--version` 只显示已激活程序的版本。此入口不安装或调用管理员助手，并禁止通过执行文件获得新权限；系统级配置仍走独立的授权步骤。移动独立程序或更换公钥后，需重新创建入口。

已有独立签名的 Linux x86_64 包时，维护者可用 `--stage-release-feed ARCHIVE MANIFEST SIGNATURE --public-key HEX --to /私有父目录/新版本目录` 预检发布目录。父目录归本人所有、权限 0700。加 `--apply` 后才原子创建新版本目录，内含清单、原始签名、同名归档三份逐字节相同的文件；不会覆盖已有目录，也不会上传、部署或启动任何程序。命令检查签名、内容和归档布局，不读取私钥。独立核验公钥指纹后，维护者可另行决定是否部署到自己的 HTTPS 服务。此步骤不建立项目正式渠道或启用自动更新。

如果维护者已提供独立核验的公钥和 HTTPS 地址，可运行 `--managed-release fetch HTTPS_DIRECTORY --public-key HEX --to PRIVATE_DIR`。此命令只下载并核验版本清单与签名，不下载程序，也不改当前版本。加 `--apply` 才从同一目录下载并核验压缩包，然后切换桌面版本、保留上版以便撤回。地址须以 / 结尾，不使用登录、查询参数、代理或重定向；目录应提供 release.manifest、release.sig 和清单所列的同名压缩包。会检查系统 TLS 信任及独立发布签名；不会自动联网、启动程序或升级管理员助手。项目尚未提供正式渠道和公钥，该命令只供已有受信任分发渠道者使用。

如要在启动时检查该 HTTPS 渠道，单独创建 `steamos-toolbox/https-startup-update.json`（XDG 配置目录下，权限 0600），仅填 `https_directory`、`managed_store` 和 `public_key` 三个字段。启用后优先于桌面离线提示，但 `--check-startup-cache` 仍只读离线缓存。可用 `--check-startup-https` 单独诊断；只请求原点的清单与签名，拒绝相同版本的不同签名内容或降级，不下载程序、不安装或写配置。删掉此文件即停用。没有预设渠道或项目公钥。

已有通过签名选中的桌面版时，可用 `--upgrade-release NEW_ARCHIVE NEW_MANIFEST NEW_SIGNATURE --public-key HEX --to PRIVATE_DIR --replace CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE` 离线预检。它用同一个可信公钥验证两套文件，比对私有目录中的桌面程序及当前包的程序字节，拒绝相同版本、降级和稳定版切换到 Beta。加 `--apply` 才重新验证并原子替换私有桌面程序；不会下载、启动或修改管理员程序。这里比较的是你提供的已签名当前包，不是联网更新渠道或全局防回退记录；有意回退仍使用独立的 `--select-release` 流程。

`./steamos-toolbox --verify-release ARCHIVE MANIFEST SIGNATURE --public-key HEX` 使用你从独立可信渠道取得的原始 Ed25519 公钥（32 字节，64 个小写十六进制字符）验证签名，并核对压缩包的文件名、大小和 SHA-256。不要信任与待验包同时下载、但未经独立验证的公钥。成功只说明文件与所提供公钥签名的清单一致；不会解压、运行、安装或自动更新。项目目前尚未设置正式发布签名公钥，CI 的临时密钥不作为项目发布信任来源。

清单格式为下列六行（ASCII，每行一个 LF，包括末行；SHA-256 为 64 个小写十六进制字符）。签名文件是对清单原字节的 64 字节原始 Ed25519 签名：

```text
SteamOS Toolbox release manifest v1
target=linux-x86_64
version=0.2.0-beta.119
archive=steamos-toolbox-0.2.0-beta.119-linux-x86_64.tar.gz
size=<压缩包的精确字节数>
sha256=<压缩包的 SHA-256>
```

如需准备更新，可用 `--stage-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to /绝对路径/新目录`。仅普通用户可用，父目录须已经存在、归自己所有且他人不可写；目标目录必须不存在。它从同一份已验证的私有副本只提取两个 x86-64 ELF 程序，不安装、不运行、不创建链接、不触及现有版本。管理员程序仍须按管理员自己的可信部署流程处理，不要从普通用户可写的暂存路径直接用 sudo 运行。

如需在专用用户目录内切换版本，先创建一个由你所有、权限为 `0700` 的空目录，再使用 `--select-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR`。它只在目录中放置 `selected-steamos-toolbox`，不会启动桌面或改动已有安装。切换时追加 `--replace CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE`，对两个包重新验签，并确认当前程序与当前包完全一致才原子切换。回滚时把新旧包参数对调即可；请保留两个原包及签名。整个操作使用同一个独立可信公钥；不支持自动下载、自动迁移系统安装或更新管理员程序。

Clover 单文件升级入口支持将官方 [5175](https://github.com/CloverHackyColor/CloverBootloader/releases/tag/5175) x86-64 单引导文件升级为已校验的 [5176](https://github.com/CloverHackyColor/CloverBootloader/releases/tag/5176)。选择已挂载可写的 ESP，保存并核对整个分区的文件备份，暂存 5176，然后用 `--action clover-loader-update '/esp|clover-release-ID|esp-files-ID' --apply`。仅在已关闭 Secure Boot 时允许应用；不覆盖配置、驱动、其他启动器或改 BootOrder。输出的回滚目录可在同次启动、同一挂载内用 `--action clover-loader-rollback '/esp|clover-loader-ID' --apply` 恢复原引导文件。若更新时有可靠 GPT 分区与 FAT 卷标识，换挂载或重启后也可申请恢复，但仅当两个标识和更新后整个 EFI 分区文件树一致。未记录稳定标识的收据只接受原挂载及同次启动。拒绝非原版和已被改动的引导文件；这不是整目录重装，不适用于克隆盘判别。
