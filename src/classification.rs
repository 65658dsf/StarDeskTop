use std::path::Path;

pub const APP_GROUPS: [&str; 9] = [
    "办公学习",
    "开发工具",
    "影音娱乐",
    "社交沟通",
    "游戏",
    "创意设计",
    "浏览器",
    "系统工具",
    "其他应用",
];
pub const FILE_GROUPS: [&str; 11] = [
    "文档",
    "图片",
    "视频",
    "音频",
    "设计文件",
    "代码文件",
    "压缩包",
    "安装包",
    "文件夹",
    "网页链接",
    "其他文件",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    App(&'static str),
    File(&'static str),
}
impl Category {
    pub fn group(self) -> &'static str {
        match self {
            Self::App(name) | Self::File(name) => name,
        }
    }
}

fn game_alias(s: &str) -> bool {
    matches!(s, "zzz" | "pcl" | "hmcl" | "pcl2" | "pcl-ce")
        || [
            "绝区零",
            "zenlesszonezero",
            "zenless zone zero",
            "星布谷地",
            "三角洲",
            "delta force",
            "delta_force",
            "deltaforce",
            "我的世界",
            "minecraft",
            "pcl2_",
            "pcl2-",
            "hmcl-",
            "mihoyo launcher",
            "hoyoplay",
            "米哈游启动器",
        ]
        .iter()
        .any(|word| s.contains(word))
}
fn dev_alias(s: &str) -> bool {
    s == "dsh"
        || s.starts_with("dsh-")
        || s.starts_with("dsh ")
        || [
            "deepseek harness",
            "deepseek-harness",
            "deepseek",
            "gemini",
            "chatgpt",
            "claude",
            "codex",
            "通义灵码",
            "豆包",
            "影刀",
        ]
        .iter()
        .any(|word| s.contains(word))
}
pub fn infer(name: &str, target: &Path) -> Category {
    use Category::{App, File};
    let ext = target
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let lower = name.to_lowercase();
    let exe = target
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    // Match file types before app names. Only actual launchers, their shortcuts
    // and known game JARs get the special app-level rules.
    match ext.as_str() {
        "app" | "exe" | "com" | "appref-ms" | "msc" | "cpl" | "lnk" => {}
        "jar" if game_alias(&exe) || game_alias(&lower) => return App("游戏"),
        "url" | "website" | "webloc" if game_alias(&lower) || game_alias(&exe) => {
            return App("游戏")
        }
        "url" | "website" | "webloc" if dev_alias(&lower) || dev_alias(&exe) => {
            return App("开发工具")
        }
        "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "ppsm" | "pot" | "potx" | "odp" | "key"
        | "dps" | "xls" | "xlsx" | "xlsm" | "xlsb" | "xlt" | "xltx" | "ods" | "csv" | "tsv"
        | "numbers" | "et" | "doc" | "docx" | "docm" | "dot" | "dotx" | "odt" | "wps" | "pages" => {
            return File("办公学习")
        }
        "pdf" | "rtf" | "txt" | "md" | "epub" | "mobi" | "xmind" | "log" | "chm" | "one" => {
            return File("文档")
        }
        "swift" | "rs" | "go" | "py" | "pyw" | "cpp" | "hpp" | "h" | "c" | "js" | "ts" | "jsx"
        | "tsx" | "java" | "cs" | "json" | "sln" | "code-workspace" | "toml" | "sql" | "bat"
        | "cmd" | "ps1" | "sh" | "xml" | "html" | "css" | "yaml" | "yml" => {
            return File("代码文件")
        }
        "avi" | "webm" | "mp4" | "mkv" | "mov" | "m4v" | "wmv" | "flv" | "mpeg" | "mpg" | "3gp"
        | "rmvb" | "ogv" | "m2ts" | "mpkg" => return File("视频"),
        "mp3" | "flac" | "wav" | "aac" | "m4a" | "ogg" | "wma" | "opus" | "ape" | "aiff"
        | "mid" | "midi" => return File("音频"),
        "jpg" | "png" | "svg" | "jpeg" | "webp" | "gif" | "heic" | "bmp" | "ico" | "tiff"
        | "tif" | "avif" | "jfif" | "heif" | "raw" => return File("图片"),
        "psd" | "psb" | "ai" | "blend" | "fig" | "aep" | "prproj" | "indd" | "cdr" | "dwg"
        | "sketch" => return File("设计文件"),
        "zip" | "7z" | "rar" | "iso" | "tar" | "gz" | "bz2" | "xz" | "zst" => {
            return File("压缩包")
        }
        "msi" | "appx" | "msix" | "appxbundle" | "msixbundle" | "apk" | "pkg" | "dmg" => {
            return File("安装包")
        }
        "url" | "website" | "webloc" => return File("网页链接"),
        _ => return File("其他文件"),
    }
    let parent = target
        .parent()
        .and_then(|p| p.file_name())
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if game_alias(&exe) || game_alias(&lower) {
        return App("游戏");
    }
    if dev_alias(&exe) || dev_alias(&lower) {
        return App("开发工具");
    }
    if matches!(
        exe.as_str(),
        "word"
            | "microsoft word"
            | "microsoft excel"
            | "microsoft powerpoint"
            | "pages"
            | "keynote"
            | "numbers"
            | "winword"
            | "powerpnt"
            | "excel"
            | "wps"
            | "et"
            | "wpp"
    ) {
        return App("办公学习");
    }
    if matches!(exe.as_str(), "wallpaper32" | "wallpaper64" | "geek")
        || lower.contains("wallpaper engine")
    {
        return App("系统工具");
    }
    if matches!(exe.as_str(), "launcher" | "start" | "update") {
        if game_alias(&parent) {
            return App("游戏");
        }
        if dev_alias(&parent) {
            return App("开发工具");
        }
    }
    if matches!(
        exe.as_str(),
        "xcode"
            | "terminal"
            | "iterm"
            | "visual studio code"
            | "code"
            | "idea"
            | "idea64"
            | "devenv"
            | "wt"
            | "cmd"
            | "git"
            | "cursor"
            | "studio64"
            | "powershell"
            | "pwsh"
            | "python"
            | "codex"
    ) {
        return Category::App(APP_GROUPS[1]);
    }
    if matches!(
        exe.as_str(),
        "qq" | "tim" | "zoom" | "lark" | "teams" | "weixin" | "wxwork"
    ) {
        return Category::App(APP_GROUPS[3]);
    }
    if matches!(
        exe.as_str(),
        "ps" | "pr" | "ae" | "au" | "ai" | "blender" | "jianyingpro"
    ) {
        return Category::App(APP_GROUPS[5]);
    }
    if target
        .to_string_lossy()
        .to_lowercase()
        .contains(r"\steamapps\common\")
    {
        return Category::App(APP_GROUPS[4]);
    }
    let rules: [(usize, &[&str]); 8] = [
        (
            3,
            &[
                "微信",
                "weixin",
                "wechat",
                "钉钉",
                "dingtalk",
                "飞书",
                "feishu",
                "telegram",
                "discord",
                "腾讯会议",
                "腾讯qq",
                "slack",
                "whatsapp",
                "qqnt",
                "skype",
                "yy语音",
                "teams",
            ],
        ),
        (
            6,
            &[
                "浏览器",
                "chrome",
                "firefox",
                "msedge",
                "microsoft edge",
                "vivaldi",
                "brave",
                "opera",
                "chromium",
                "waterfox",
            ],
        ),
        (
            1,
            &[
                "visual studio",
                "vscode",
                "codex",
                "cursor",
                "gitkraken",
                "github",
                "docker",
                "postman",
                "jetbrains",
                "webstorm",
                "clion",
                "pycharm",
                "android studio",
                "git bash",
                "terminal",
                "终端",
                "notepad++",
                "sublime",
                "rustrover",
                "rider",
                "goland",
                "intellij",
                "navicat",
                "devtools",
                "trae",
                "eclipse",
                "windsurf",
                "unity hub",
            ],
        ),
        (
            5,
            &[
                "live2d",
                "cubism editor",
                "photoshop",
                "illustrator",
                "figma",
                "adobe premiere",
                "after effects",
                "lightroom",
                "indesign",
                "blender",
                "剪映",
                "capcut",
                "davinci",
                "affinity",
                "cinema 4d",
                "coreldraw",
                "autocad",
                "画图",
                "sketch",
                "像素",
                "krita",
                "gimp",
                "设计",
            ],
        ),
        (
            4,
            &[
                "steam",
                "epicgames",
                "epic games",
                "battle.net",
                "wegame",
                "游戏",
                "原神",
                "崩坏",
                "星穹铁道",
                "英雄联盟",
                "minecraft",
                "起动器",
                "启动器",
                "riot client",
                "xbox",
                "ubisoft",
                "hoyoplay",
                "米哈游",
                "战网",
                "gog galaxy",
            ],
        ),
        (
            2,
            &[
                "音乐",
                "视频",
                "影音",
                "播放器",
                "哔哩哔哩",
                "抖音",
                "bilibili",
                "vlc",
                "spotify",
                "cloudmusic",
                "potplayer",
                "mpv",
                "qqmusic",
                "网易云",
                "酷狗",
                "爱奇艺",
                "iqiyi",
                "虎牙直播",
                "腾讯视频",
                "obs64",
                "obs studio",
                "酷我",
                "foobar2000",
            ],
        ),
        (
            0,
            &[
                "word",
                "powerpnt",
                "powerpoint",
                "office",
                "excel",
                "outlook",
                "onenote",
                "wps",
                "notion",
                "obsidian",
                "acrobat",
                "reader",
                "笔记",
                "词典",
                "文档",
                "网课",
                "课堂",
                "有道",
                "翻译",
                "邮箱",
                "邮件",
                "拾课",
                "电子税务局",
                "网银助手",
                "腾讯文档",
                "xmind",
            ],
        ),
        (
            7,
            &[
                "设置",
                "控制面板",
                "资源管理器",
                "驱动",
                "安全",
                "卫士",
                "管家",
                "压缩",
                "解压",
                "工具",
                "网盘",
                "下载",
                "迅雷",
                "easytier",
                "localsend",
                "simpletools",
                "uu远程",
                "wiztree",
                "xiberia x hub",
                "小米互联服务",
                "campus link",
                "snipaste",
                "winrar",
                "7-zip",
                "7zfm",
                "bandizip",
                "everything",
                "powertoys",
                "wallpaper",
                "stardesk",
                "v2ray",
                "clash",
                "remote",
                "todesk",
                "向日葵",
                "rustdesk",
                "nvidia",
                "geforce",
                "calculator",
                "计算器",
                "磁盘",
                "回收站",
                "截图",
                "百度网盘",
                "onedrive",
            ],
        ),
    ];
    for label in [&exe, &lower, &parent] {
        for (idx, words) in rules {
            if words.iter().any(|word| label.contains(word)) {
                return Category::App(APP_GROUPS[idx]);
            }
        }
    }
    App("其他应用")
}
