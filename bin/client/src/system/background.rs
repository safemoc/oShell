use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

use image::{ImageFormat, ImageReader, Limits};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fit {
    #[default]
    Cover,
    Contain,
    Stretch,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Align {
    Start,
    #[default]
    Center,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Slot {
    A,
    B,
}

impl Slot {
    pub(crate) fn next(current: Option<Self>) -> Self {
        if current == Some(Self::A) {
            Self::B
        } else {
            Self::A
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::A => "background-a.image",
            Self::B => "background-b.image",
        }
    }

    pub(crate) fn path(self) -> io::Result<PathBuf> {
        let parent = crate::config::config_path()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .ok_or_else(|| io::Error::other("找不到配置目录"))?;
        Ok(parent.join(self.name()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub(crate) slot: Option<Slot>,
    pub(crate) opacity: u8,
    pub(crate) panel_opacity: u8,
    pub(crate) fit: Fit,
    pub(crate) x: Align,
    pub(crate) y: Align,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            slot: None,
            opacity: 45,
            panel_opacity: 85,
            fit: Fit::Cover,
            x: Align::Center,
            y: Align::Center,
        }
    }
}

impl Preferences {
    pub(crate) fn normalized(mut self) -> Self {
        self.opacity = self.opacity.min(100);
        self.panel_opacity = self.panel_opacity.clamp(65, 100);
        self
    }
}

pub(crate) struct Media {
    pub(crate) bytes: Vec<u8>,
    pub(crate) pixels: image::RgbaImage,
}

pub(crate) fn read(path: &Path) -> Result<Media, String> {
    let read_bytes = || -> io::Result<Vec<u8>> {
        if !path.is_absolute() || !fs::metadata(path)?.is_file() {
            return Err(io::Error::other("请选择本地普通图片文件"));
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    decode(read_bytes().map_err(|error| format!("无法读取图片：{error}"))?)
}

fn decode(bytes: Vec<u8>) -> Result<Media, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err("图片不能超过 16 MB。".into());
    }
    let mut reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| "无法识别图片。")?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return Err("请选择 PNG、JPEG 或 WebP 图片。".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    use image::ImageDecoder;
    if decoder.dimensions().0 > MAX_EDGE || decoder.dimensions().1 > MAX_EDGE {
        return Err("图片尺寸不能超过 4096 × 4096。".into());
    }
    let orientation = decoder.orientation().map_err(decode_error)?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    image.apply_orientation(orientation);
    Ok(Media {
        pixels: image.into_rgba8(),
        bytes,
    })
}

fn decode_error(error: image::ImageError) -> String {
    if matches!(error, image::ImageError::Limits(_)) {
        "图片尺寸或解码用量过大，最大尺寸为 4096 × 4096。".into()
    } else {
        "图片已损坏或无法解码。".into()
    }
}

pub(crate) fn store(slot: Slot, bytes: &[u8]) -> io::Result<()> {
    store_at(&slot.path()?, bytes)
}

fn store_at(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("找不到配置目录"))?;
    fs::create_dir_all(parent)?;
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub(crate) fn discard(slot: Slot) {
    if let Ok(path) = slot.path() {
        let _ = fs::remove_file(path);
    }
}

pub(crate) fn discard_all() {
    discard(Slot::A);
    discard(Slot::B);
}

pub(crate) fn choose() -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut cmd = Command::new("zenity");
        cmd.args([
            "--file-selection",
            &format!("--title={}", crate::i18n::localize("选择背景图片")),
            &format!(
                "--file-filter={}",
                crate::i18n::localize("图片 | *.png *.PNG *.jpg *.JPG *.jpeg *.JPEG *.webp *.WEBP")
            ),
            &format!("--file-filter={}", crate::i18n::localize("所有文件 | *")),
        ]);
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = Command::new("/usr/bin/osascript");
        cmd.args([
            "-e",
            "try",
            "-e",
            "return POSIX path of (choose file with prompt \"Choose background image\")",
            "-e",
            "on error number -128",
            "-e",
            "return \"\"",
            "-e",
            "end try",
        ]);
        cmd
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("powershell.exe");
        cmd.creation_flags(0x08000000).args(["-NoProfile", "-STA", "-Command",
            "[Console]::OutputEncoding=[Text.UTF8Encoding]::new(); Add-Type -AssemblyName System.Windows.Forms; $d=[System.Windows.Forms.OpenFileDialog]::new(); $d.Filter='Images|*.png;*.jpg;*.jpeg;*.webp'; if($d.ShowDialog() -eq 'OK'){ [Console]::WriteLine($d.FileName) }"]);
        cmd
    };

    let output = command
        .output()
        .map_err(|_| "无法打开文件选择器，请输入图片完整路径。")?;
    if cfg!(target_os = "linux") && output.status.code() == Some(1) && output.stderr.is_empty() {
        return Ok(None);
    }
    if !output.status.success() {
        return Err("无法打开文件选择器，请输入图片完整路径。".into());
    }
    let path =
        String::from_utf8(output.stdout).map_err(|_| "文件名无法读取，请输入图片完整路径。")?;
    let path = path.trim_end_matches(['\r', '\n']);
    Ok((!path.is_empty()).then(|| PathBuf::from(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_supported_images_and_rejects_invalid_input() {
        let folder = tempfile::tempdir().unwrap();
        let original = folder.path().join("原图.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]))
            .save(&original)
            .unwrap();
        let media = read(&original).unwrap();
        assert_eq!(media.pixels.dimensions(), (2, 3));
        let copy = folder.path().join(Slot::A.name());
        store_at(&copy, &media.bytes).unwrap();
        fs::remove_file(original).unwrap();
        assert_eq!(read(&copy).unwrap().pixels, media.pixels);
        assert!(read(folder.path()).is_err());
        assert!(read(Path::new("relative.png")).is_err());
        assert!(decode(vec![0; MAX_FILE as usize + 1]).is_err());
        assert!(decode(b"GIF89a".to_vec()).is_err());
        assert!(decode(b"\x89PNG\r\n\x1a\n".to_vec()).is_err());
        let wide = folder.path().join("wide.png");
        image::RgbaImage::new(MAX_EDGE + 1, 1).save(&wide).unwrap();
        assert!(read(&wide).is_err());
    }

    #[test]
    fn jpeg_and_webp_are_decoded_from_contents() {
        let image = image::DynamicImage::new_rgb8(4, 5);
        for format in [ImageFormat::Jpeg, ImageFormat::WebP] {
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, format).unwrap();
            assert_eq!(
                decode(bytes.into_inner()).unwrap().pixels.dimensions(),
                (4, 5)
            );
        }
    }
}
