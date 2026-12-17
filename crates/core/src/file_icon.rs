//! File icon kinds for the sidebar, selected from a file's name and extension.

/// Icon shown beside a file in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileIcon {
    Html,
    Css,
    JavaScript,
    TypeScript,
    Python,
    Xml,
    Php,
    Json,
    Markdown,
    Image,
    Video,
    Audio,
    Font,
    Config,
    Git,
    Readme,
    License,
    Text,
    Unsupported,
}

/// Pick the sidebar icon for a file name (not a folder).
pub fn file_icon(name: &str) -> FileIcon {
    let lower = name.to_ascii_lowercase();
    if is_license_name(&lower) {
        return FileIcon::License;
    }
    if lower == "readme" || lower.starts_with("readme.") {
        return FileIcon::Readme;
    }
    if matches!(
        lower.as_str(),
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitconfig"
    ) {
        return FileIcon::Git;
    }
    if lower == ".env"
        || matches!(
            lower.as_str(),
            ".editorconfig" | ".prettierrc" | ".eslintrc" | ".babelrc"
        )
    {
        return FileIcon::Config;
    }
    let extension = lower
        .rsplit_once('.')
        .map_or("", |(_, extension)| extension);
    match extension {
        "html" | "htm" => FileIcon::Html,
        "css" => FileIcon::Css,
        "js" | "mjs" | "cjs" | "jsx" => FileIcon::JavaScript,
        "ts" | "mts" | "cts" | "tsx" => FileIcon::TypeScript,
        "py" | "pyi" | "pyw" => FileIcon::Python,
        "xml" | "xsl" | "xsd" => FileIcon::Xml,
        "php" | "phtml" => FileIcon::Php,
        "json" | "jsonc" | "jsonl" => FileIcon::Json,
        "md" | "markdown" => FileIcon::Markdown,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" | "avif"
        | "svg" | "psd" => FileIcon::Image,
        "mp4" | "webm" | "mov" | "mkv" | "avi" | "wmv" | "m4v" | "flv" | "mpg" | "mpeg" | "3gp" => {
            FileIcon::Video
        }
        "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" | "wma" | "opus" | "mid" | "midi" => {
            FileIcon::Audio
        }
        "ttf" | "otf" | "woff" | "woff2" | "eot" => FileIcon::Font,
        "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "properties" | "config" => {
            FileIcon::Config
        }
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "lz4" | "iso"
        | "dmg" | "exe" | "msi" | "dll" | "so" | "dylib" | "bin" | "dat" | "o" | "obj" | "lib"
        | "a" | "class" | "jar" | "war" | "ear" | "apk" | "ipa" | "deb" | "rpm" | "pdf" | "doc"
        | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "db" | "sqlite"
        | "sqlite3" | "mdb" | "jks" | "keystore" | "p12" | "pfx" | "wasm" | "pyc" | "pyo"
        | "whl" | "egg" | "der" | "lockb" => FileIcon::Unsupported,
        _ => {
            if matches!(lower.as_str(), "dockerfile" | "makefile" | "cmakelists.txt") {
                FileIcon::Config
            } else {
                FileIcon::Text
            }
        }
    }
}

fn is_license_name(lower: &str) -> bool {
    ["license", "licence", "copying"].iter().any(|base| {
        lower == *base
            || lower
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('-'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_extensions_map_to_their_icons() {
        for (name, want) in [
            ("index.html", FileIcon::Html),
            ("page.HTM", FileIcon::Html),
            ("style.css", FileIcon::Css),
            ("app.js", FileIcon::JavaScript),
            ("app.mjs", FileIcon::JavaScript),
            ("app.cjs", FileIcon::JavaScript),
            ("app.jsx", FileIcon::JavaScript),
            ("app.ts", FileIcon::TypeScript),
            ("app.mts", FileIcon::TypeScript),
            ("app.cts", FileIcon::TypeScript),
            ("app.tsx", FileIcon::TypeScript),
            ("main.py", FileIcon::Python),
            ("types.pyi", FileIcon::Python),
            ("doc.xml", FileIcon::Xml),
            ("doc.xsl", FileIcon::Xml),
            ("doc.xsd", FileIcon::Xml),
            ("index.php", FileIcon::Php),
            ("data.json", FileIcon::Json),
            ("data.jsonc", FileIcon::Json),
            ("events.jsonl", FileIcon::Json),
            ("README.md", FileIcon::Readme),
            ("notes.md", FileIcon::Markdown),
        ] {
            assert_eq!(file_icon(name), want, "{name}");
        }
    }

    #[test]
    fn media_audio_and_font_extensions_have_icons() {
        for (name, want) in [
            ("logo.png", FileIcon::Image),
            ("photo.JPG", FileIcon::Image),
            ("icon.svg", FileIcon::Image),
            ("clip.mp4", FileIcon::Video),
            ("song.mp3", FileIcon::Audio),
            ("Inter-Regular.ttf", FileIcon::Font),
            ("font.woff2", FileIcon::Font),
        ] {
            assert_eq!(file_icon(name), want, "{name}");
        }
    }

    #[test]
    fn special_names_and_config_files_are_recognised() {
        for (name, want) in [
            ("LICENSE", FileIcon::License),
            ("license.md", FileIcon::License),
            ("LICENCE.txt", FileIcon::License),
            ("COPYING", FileIcon::License),
            ("README", FileIcon::Readme),
            ("readme.txt", FileIcon::Readme),
            (".gitignore", FileIcon::Git),
            (".gitattributes", FileIcon::Git),
            (".env", FileIcon::Config),
            (".editorconfig", FileIcon::Config),
            ("Cargo.toml", FileIcon::Config),
            ("config.yaml", FileIcon::Config),
            ("settings.ini", FileIcon::Config),
            ("Dockerfile", FileIcon::Config),
        ] {
            assert_eq!(file_icon(name), want, "{name}");
        }
    }

    #[test]
    fn unknown_openable_files_are_text_and_binaries_are_unsupported() {
        for name in [
            ".env.example",
            "notes.txt",
            "script.sh",
            "data.csv",
            "noext",
        ] {
            assert_eq!(file_icon(name), FileIcon::Text, "{name}");
        }
        for name in [
            "archive.ZIP",
            "store.jks",
            "setup.exe",
            "doc.pdf",
            "db.sqlite",
        ] {
            assert_eq!(file_icon(name), FileIcon::Unsupported, "{name}");
        }
    }
}
