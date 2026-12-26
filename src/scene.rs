//! Native, read-only previews for single-background desktop scenes. Resolve
//! scene -> model -> material -> texture. Never execute scripts or extract files.
//! Complex layered scenes keep the author's preview instead of a partial layer.
use crate::mpkg::{directory, normalize, Member};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};

pub enum Preview {
    Video(Member),
    Image(Blocks),
}

pub struct Blocks {
    pub width: u32,
    pub height: u32,
    pub stored_width: u32,
    pub stored_height: u32,
    pub bytes: Vec<u8>,
}

struct Scene {
    file: BufReader<File>,
    index: BTreeMap<String, Member>,
}

fn pair(value: &Value) -> Option<[f32; 2]> {
    let mut values = value.as_str()?.split_ascii_whitespace();
    Some([values.next()?.parse().ok()?, values.next()?.parse().ok()?])
}

impl Scene {
    fn entry(&self, name: &str) -> Result<Member> {
        self.index
            .get(&normalize(name)?)
            .copied()
            .context("未找到场景资源")
    }
    fn json(&mut self, name: &str) -> Result<Value> {
        let part = self.entry(name)?;
        ensure!(
            part.len > 0 && part.len <= 2 * 1024 * 1024,
            "场景描述大小超限"
        );
        self.file.seek(SeekFrom::Start(part.offset))?;
        let mut buf = vec![0; part.len as usize];
        self.file.read_exact(&mut buf)?;
        Ok(serde_json::from_slice(
            buf.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&buf),
        )?)
    }
    fn primary(&mut self) -> Result<Member> {
        let scene = self.json("scene.json")?;
        let projection = &scene["general"]["orthogonalprojection"];
        let width = projection["width"].as_f64().context("缺少画布宽度")? as f32;
        let height = projection["height"].as_f64().context("缺少画布高度")? as f32;
        ensure!(width > 0. && height > 0.);
        let mut models = BTreeSet::new();
        for obj in scene["objects"].as_array().context("缺少场景图层")? {
            let Some(name) = obj["image"].as_str() else {
                continue;
            };
            if obj["visible"] == false || name.starts_with("models/util/") {
                continue;
            }
            let (Some([w, h]), Some([x, y])) = (pair(&obj["size"]), pair(&obj["origin"])) else {
                continue;
            };
            if (w - width).abs() <= 1.
                && (h - height).abs() <= 1.
                && (x - width / 2.).abs() <= 1.
                && (y - height / 2.).abs() <= 1.
            {
                models.insert(name);
            }
        }
        ensure!(models.len() == 1, "无法确定唯一的场景底图");
        let model = self.json(models.first().unwrap())?;
        let material = self.json(model["material"].as_str().context("缺少材质")?)?;
        let name = material["passes"][0]["textures"][0]
            .as_str()
            .context("缺少主纹理")?;
        self.entry(&format!("materials/{name}.tex"))
    }
    fn texture(&mut self, part: Member) -> Result<Preview> {
        // The first mip stores either an MP4 byte stream or a packed GPU image.
        // TEXB0004 adds one field before the mip count.
        let mut header = [0u8; 100];
        ensure!(part.len >= header.len() as u64);
        self.file.seek(SeekFrom::Start(part.offset))?;
        self.file.read_exact(&mut header)?;
        ensure!(&header[..18] == b"TEXV0005\0TEXI0001\0");
        let field = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
        let mip = match &header[46..55] {
            b"TEXB0003\0" => 63,
            b"TEXB0004\0" => 67,
            _ => anyhow::bail!("未知的场景纹理格式"),
        };
        ensure!(field(55) == 1 && field(mip) > 0);
        let (width, height) = (field(34), field(38));
        let (stored_width, stored_height) = (field(mip + 4), field(mip + 8));
        let (compression, raw, len) = (field(mip + 12), field(mip + 16), field(mip + 20));
        let start = mip + 24;
        ensure!(len > 0 && start as u64 + u64::from(len) <= part.len);
        let data = Member {
            offset: part.offset + start as u64,
            len: u64::from(len),
        };
        if compression == 0 && len >= 12 && &header[start + 4..start + 8] == b"ftyp" {
            return Ok(Preview::Video(data));
        }
        // TEX format 7 is BC1. Padding belongs to the stored mip, not the
        // visible picture. Cap both allocation sizes before decoding the block.
        ensure!(
            field(18) == 7 && stored_width.is_multiple_of(4) && stored_height.is_multiple_of(4)
        );
        ensure!(width > 0 && height > 0 && width <= stored_width && height <= stored_height);
        ensure!(
            stored_width <= 8192
                && stored_height <= 8192
                && stored_width * stored_height <= 16_777_216
        );
        let expected = stored_width as usize * stored_height as usize / 2;
        ensure!(len as usize <= expected + expected / 255 + 16);
        self.file.seek(SeekFrom::Start(data.offset))?;
        let mut bytes = vec![0; len as usize];
        self.file.read_exact(&mut bytes)?;
        if compression == 1 {
            ensure!(raw as usize == expected);
            let mut out = vec![0; expected];
            ensure!(
                lz4_flex::block::decompress_into(&bytes, &mut out).ok() == Some(expected),
                "无效的场景图像"
            );
            bytes = out;
        } else {
            ensure!(compression == 0 && bytes.len() == expected);
        }
        Ok(Preview::Image(Blocks {
            width,
            height,
            stored_width,
            stored_height,
            bytes,
        }))
    }
}

pub fn open(path: &Path) -> Result<Preview> {
    let mut file = BufReader::new(File::open(path)?);
    let size = file.get_ref().metadata()?.len();
    let index = directory(&mut file, size, b"PKGV")?;
    let mut scene = Scene { file, index };
    let entry = scene.primary()?;
    scene.texture(entry)
}
