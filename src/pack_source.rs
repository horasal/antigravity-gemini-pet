use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use image::RgbaImage;
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ZIP_COMMENT: usize = 65_535;
const EOCD_MIN_LEN: usize = 22;

#[derive(Debug, Clone)]
pub struct ZipEntryMeta {
    pub compression_method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
}

#[derive(Debug, Clone)]
enum ZipBacking {
    File(PathBuf),
    #[cfg(test)]
    Bytes(Arc<[u8]>),
}

#[derive(Debug, Clone)]
pub struct ZipIndex {
    backing: ZipBacking,
    entries: HashMap<String, ZipEntryMeta>,
}

impl ZipIndex {
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let mut file =
            File::open(path).map_err(|e| format!("open zip {}: {e}", path.display()))?;
        let file_len = file
            .metadata()
            .map_err(|e| format!("stat zip {}: {e}", path.display()))?
            .len();
        if file_len < EOCD_MIN_LEN as u64 {
            return Err(format!("zip {} is too small ({} bytes)", path.display(), file_len));
        }
        let tail_len = file_len.min((EOCD_MIN_LEN + MAX_ZIP_COMMENT) as u64) as usize;
        let tail_start = file_len - tail_len as u64;
        file.seek(SeekFrom::Start(tail_start))
            .map_err(|e| format!("seek zip tail {}: {e}", path.display()))?;
        let mut tail = vec![0u8; tail_len];
        file.read_exact(&mut tail)
            .map_err(|e| format!("read zip tail {}: {e}", path.display()))?;

        let (cd_offset, cd_size) = parse_eocd(&tail, file_len)?;
        if cd_offset + cd_size > file_len {
            return Err(format!(
                "zip {} central directory extends past EOF ({} + {} > {})",
                path.display(),
                cd_offset,
                cd_size,
                file_len
            ));
        }

        let mut cd_buf = vec![0u8; cd_size as usize];
        file.seek(SeekFrom::Start(cd_offset))
            .map_err(|e| format!("seek zip central directory {}: {e}", path.display()))?;
        file.read_exact(&mut cd_buf)
            .map_err(|e| format!("read zip central directory {}: {e}", path.display()))?;

        let entries = parse_central_directory(&cd_buf, file_len)?;
        Ok(Self {
            backing: ZipBacking::File(path.to_path_buf()),
            entries,
        })
    }

    #[cfg(test)]
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, String> {
        let file_len = bytes.len() as u64;
        if file_len < EOCD_MIN_LEN as u64 {
            return Err(format!("zip buffer too small ({file_len} bytes)"));
        }
        let tail_len = bytes.len().min(EOCD_MIN_LEN + MAX_ZIP_COMMENT);
        let tail = &bytes[bytes.len() - tail_len..];
        let (cd_offset, cd_size) = parse_eocd(tail, file_len)?;
        if cd_offset + cd_size > file_len {
            return Err("zip central directory extends past EOF".to_string());
        }
        let cd_buf = &bytes[cd_offset as usize..(cd_offset + cd_size) as usize];
        let entries = parse_central_directory(cd_buf, file_len)?;
        Ok(Self {
            backing: ZipBacking::Bytes(Arc::from(bytes)),
            entries,
        })
    }

    pub fn contains(&self, rel: &str) -> bool {
        let Ok(norm) = normalize_rel_lookup(rel) else {
            return false;
        };
        if self.entries.contains_key(&norm) {
            return true;
        }
        self.entries
            .keys()
            .any(|k| k.eq_ignore_ascii_case(&norm))
    }

    pub fn read_bytes(&self, rel: &str) -> Result<Vec<u8>, String> {
        let norm = normalize_rel_lookup(rel)?;
        let meta = self
            .entries
            .get(&norm)
            .or_else(|| {
                self.entries
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&norm))
                    .map(|(_, v)| v)
            })
            .ok_or_else(|| format!("zip entry not found: {norm}"))?;

        if meta.uncompressed_size > MAX_ENTRY_BYTES {
            return Err(format!(
                "zip entry {norm} exceeds {} MB limit ({} bytes)",
                MAX_ENTRY_BYTES / (1024 * 1024),
                meta.uncompressed_size
            ));
        }

        let compressed = match &self.backing {
            #[cfg(test)]
            ZipBacking::Bytes(buf) => {
                let lfh_off = meta.local_header_offset as usize;
                let (name_len, extra_len) =
                    parse_local_header(buf.get(lfh_off..lfh_off + 30).ok_or_else(|| {
                        format!("zip entry {norm} local header out of bounds")
                    })?)?;
                let data_start = lfh_off
                    .checked_add(30)
                    .and_then(|v| v.checked_add(name_len))
                    .and_then(|v| v.checked_add(extra_len))
                    .ok_or_else(|| format!("zip entry {norm} offset overflow"))?;
                let data_end = data_start
                    .checked_add(meta.compressed_size as usize)
                    .ok_or_else(|| format!("zip entry {norm} compressed size overflow"))?;
                buf.get(data_start..data_end)
                    .ok_or_else(|| format!("zip entry {norm} data out of bounds"))?
                    .to_vec()
            }
            ZipBacking::File(path) => {
                let mut file = File::open(path)
                    .map_err(|e| format!("open zip {}: {e}", path.display()))?;
                file.seek(SeekFrom::Start(meta.local_header_offset))
                    .map_err(|e| format!("seek lfh {}: {e}", path.display()))?;
                let mut lfh = [0u8; 30];
                file.read_exact(&mut lfh)
                    .map_err(|e| format!("read lfh {norm}: {e}"))?;
                let (name_len, extra_len) = parse_local_header(&lfh)?;
                let skip = name_len as i64 + extra_len as i64;
                if skip > 0 {
                    file.seek(SeekFrom::Current(skip))
                        .map_err(|e| format!("seek entry data {norm}: {e}"))?;
                }
                let mut buf = vec![0u8; meta.compressed_size as usize];
                file.read_exact(&mut buf)
                    .map_err(|e| format!("read compressed entry {norm}: {e}"))?;
                buf
            }
        };

        let raw = match meta.compression_method {
            0 => {
                if compressed.len() as u64 != meta.uncompressed_size {
                    return Err(format!(
                        "zip store entry {norm} size mismatch: expected {}, got {}",
                        meta.uncompressed_size,
                        compressed.len()
                    ));
                }
                compressed
            }
            8 => {
                let mut decoder = DeflateDecoder::new(&compressed[..]).take(MAX_ENTRY_BYTES + 1);
                let mut out = Vec::with_capacity(meta.uncompressed_size as usize);
                decoder
                    .read_to_end(&mut out)
                    .map_err(|e| format!("inflate zip entry {norm}: {e}"))?;
                if out.len() as u64 != meta.uncompressed_size {
                    return Err(format!(
                        "zip deflate entry {norm} size mismatch: expected {}, got {}",
                        meta.uncompressed_size,
                        out.len()
                    ));
                }
                out
            }
            other => {
                return Err(format!(
                    "unsupported zip compression method {other} for {norm}"
                ));
            }
        };

        let crc = crc32fast::hash(&raw);
        if crc != meta.crc32 {
            return Err(format!(
                "zip CRC32 mismatch for {norm}: expected {:#010x}, got {:#010x}",
                meta.crc32, crc
            ));
        }
        Ok(raw)
    }
}

#[derive(Debug, Clone)]
pub enum PackSource {
    Directory(PathBuf),
    Zip {
        path: PathBuf,
        index: Arc<ZipIndex>,
    },
}

impl PackSource {
    pub fn open(path: &Path) -> Result<Self, String> {
        if path.is_dir() {
            return Ok(Self::Directory(path.to_path_buf()));
        }
        if path.is_file() {
            let index = Arc::new(ZipIndex::from_file(path)?);
            return Ok(Self::Zip {
                path: path.to_path_buf(),
                index,
            });
        }
        Err(format!("pack path does not exist: {}", path.display()))
    }

    #[cfg(test)]
    pub fn from_zip_bytes(path: PathBuf, bytes: Vec<u8>) -> Result<Self, String> {
        Ok(Self::Zip {
            path,
            index: Arc::new(ZipIndex::from_bytes(bytes)?),
        })
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Directory(dir) => dir,
            Self::Zip { path, .. } => path,
        }
    }

    #[cfg(test)]
    pub fn is_zip(&self) -> bool {
        matches!(self, Self::Zip { .. })
    }

    pub fn exists(&self, rel: &str) -> bool {
        match self {
            Self::Directory(dir) => join_safe_rel(dir, rel).map(|p| p.exists()).unwrap_or(false),
            Self::Zip { index, .. } => index.contains(rel),
        }
    }

    pub fn read_bytes(&self, rel: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Directory(dir) => {
                let p = join_safe_rel(dir, rel)?;
                fs::read(&p).map_err(|e| format!("read {}: {e}", p.display()))
            }
            Self::Zip { index, .. } => index.read_bytes(rel),
        }
    }

    pub fn read_to_string(&self, rel: &str) -> Result<String, String> {
        let bytes = self.read_bytes(rel)?;
        let s = String::from_utf8(bytes)
            .map_err(|e| format!("decode UTF-8 for {rel} in {}: {e}", self.path().display()))?;
        Ok(s.strip_prefix('\u{feff}').unwrap_or(&s).to_string())
    }

    pub fn load_rgba_image(&self, rel: &str) -> Result<RgbaImage, String> {
        let bytes = self.read_bytes(rel)?;
        let img = image::load_from_memory(&bytes).map_err(|e| {
            format!(
                "decode image {rel} from {}: {e}",
                self.path().display()
            )
        })?;
        Ok(img.to_rgba8())
    }
}

/// Package a pack directory into a standard `.zip` archive using Store for pre-compressed images
/// and Deflate for text/config/font assets. Preview renders (`preview_*.png`) are excluded.
pub fn write_dir_to_zip(src_dir: &Path, zip_path: &Path) -> Result<usize, String> {
    if !src_dir.is_dir() {
        return Err(format!("source pack dir does not exist: {}", src_dir.display()));
    }
    if let Some(parent) = zip_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create zip parent dir {}: {e}", parent.display()))?;
    }

    let mut tmp_os = zip_path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);

    let canonical_zip = fs::canonicalize(zip_path).ok();
    let canonical_tmp = fs::canonicalize(&tmp_path).ok();
    let exclusions = [
        zip_path.to_path_buf(),
        tmp_path.clone(),
        canonical_zip.unwrap_or_else(|| zip_path.to_path_buf()),
        canonical_tmp.unwrap_or_else(|| tmp_path.clone()),
    ];

    let mut files = Vec::new();
    collect_pack_files(src_dir, Path::new(""), &exclusions, &mut files)?;
    files.sort();

    struct PendingCdRecord {
        name_bytes: Vec<u8>,
        method: u16,
        crc32: u32,
        compressed_size: u32,
        uncompressed_size: u32,
        local_header_offset: u32,
    }

    let write_res = (|| -> Result<usize, String> {
        let mut out = File::create(&tmp_path)
            .map_err(|e| format!("create temp zip {}: {e}", tmp_path.display()))?;
        let mut offset: u64 = 0;
        let mut cd_records = Vec::with_capacity(files.len());

        // Fixed reproducible DOS time/date (2025-01-01 00:00:00)
        const DOS_TIME: u16 = 0;
        const DOS_DATE: u16 = (45 << 9) | (1 << 5) | 1;
        const UTF8_FLAG: u16 = 0x0800;

        for rel in &files {
            let full = src_dir.join(rel);
            let raw = fs::read(&full).map_err(|e| format!("read {}: {e}", full.display()))?;
            let raw_len = u32::try_from(raw.len())
                .map_err(|_| format!("file too large for zip32: {}", full.display()))?;
            let crc = crc32fast::hash(&raw);

            let use_store = should_store_extension(rel);
            let (method, payload): (u16, Vec<u8>) = if use_store {
                (0, raw)
            } else {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(&raw)
                    .map_err(|e| format!("deflate {}: {e}", full.display()))?;
                let compressed = enc
                    .finish()
                    .map_err(|e| format!("finish deflate {}: {e}", full.display()))?;
                if compressed.len() < raw.len() {
                    (8, compressed)
                } else {
                    (0, raw)
                }
            };

            let comp_len = u32::try_from(payload.len())
                .map_err(|_| format!("compressed file too large for zip32: {}", full.display()))?;
            let local_offset = u32::try_from(offset)
                .map_err(|_| "zip archive exceeds 4 GiB zip32 limit".to_string())?;
            let name_bytes = rel.as_bytes().to_vec();
            let name_len = u16::try_from(name_bytes.len())
                .map_err(|_| format!("zip entry path too long: {rel}"))?;

            let mut lfh = [0u8; 30];
            lfh[0..4].copy_from_slice(&0x0403_4b50u32.to_le_bytes());
            lfh[4..6].copy_from_slice(&20u16.to_le_bytes());
            lfh[6..8].copy_from_slice(&UTF8_FLAG.to_le_bytes());
            lfh[8..10].copy_from_slice(&method.to_le_bytes());
            lfh[10..12].copy_from_slice(&DOS_TIME.to_le_bytes());
            lfh[12..14].copy_from_slice(&DOS_DATE.to_le_bytes());
            lfh[14..18].copy_from_slice(&crc.to_le_bytes());
            lfh[18..22].copy_from_slice(&comp_len.to_le_bytes());
            lfh[22..26].copy_from_slice(&raw_len.to_le_bytes());
            lfh[26..28].copy_from_slice(&name_len.to_le_bytes());
            lfh[28..30].copy_from_slice(&0u16.to_le_bytes());

            out.write_all(&lfh)
                .and_then(|_| out.write_all(&name_bytes))
                .and_then(|_| out.write_all(&payload))
                .map_err(|e| format!("write zip entry {rel}: {e}"))?;
            offset += lfh.len() as u64 + name_bytes.len() as u64 + payload.len() as u64;

            cd_records.push(PendingCdRecord {
                name_bytes,
                method,
                crc32: crc,
                compressed_size: comp_len,
                uncompressed_size: raw_len,
                local_header_offset: local_offset,
            });
        }

        let cd_offset = u32::try_from(offset)
            .map_err(|_| "zip central directory offset exceeds 4 GiB".to_string())?;
        let mut cd_size: u64 = 0;

        for rec in &cd_records {
            let name_len = rec.name_bytes.len() as u16;
            let mut cdh = [0u8; 46];
            cdh[0..4].copy_from_slice(&0x0201_4b50u32.to_le_bytes());
            cdh[4..6].copy_from_slice(&20u16.to_le_bytes());
            cdh[6..8].copy_from_slice(&20u16.to_le_bytes());
            cdh[8..10].copy_from_slice(&UTF8_FLAG.to_le_bytes());
            cdh[10..12].copy_from_slice(&rec.method.to_le_bytes());
            cdh[12..14].copy_from_slice(&DOS_TIME.to_le_bytes());
            cdh[14..16].copy_from_slice(&DOS_DATE.to_le_bytes());
            cdh[16..20].copy_from_slice(&rec.crc32.to_le_bytes());
            cdh[20..24].copy_from_slice(&rec.compressed_size.to_le_bytes());
            cdh[24..28].copy_from_slice(&rec.uncompressed_size.to_le_bytes());
            cdh[28..30].copy_from_slice(&name_len.to_le_bytes());
            // external attrs: regular file (0)
            cdh[42..46].copy_from_slice(&rec.local_header_offset.to_le_bytes());

            out.write_all(&cdh)
                .and_then(|_| out.write_all(&rec.name_bytes))
                .map_err(|e| format!("write zip central directory: {e}"))?;
            cd_size += cdh.len() as u64 + rec.name_bytes.len() as u64;
        }

        let cd_size_u32 = u32::try_from(cd_size)
            .map_err(|_| "zip central directory size exceeds 4 GiB".to_string())?;
        let count_u16 = u16::try_from(cd_records.len())
            .map_err(|_| "zip entry count exceeds 65535 limit".to_string())?;

        let mut eocd = [0u8; 22];
        eocd[0..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
        eocd[8..10].copy_from_slice(&count_u16.to_le_bytes());
        eocd[10..12].copy_from_slice(&count_u16.to_le_bytes());
        eocd[12..16].copy_from_slice(&cd_size_u32.to_le_bytes());
        eocd[16..20].copy_from_slice(&cd_offset.to_le_bytes());

        out.write_all(&eocd)
            .and_then(|_| out.flush())
            .map_err(|e| format!("write zip EOCD: {e}"))?;
        drop(out);

        fs::rename(&tmp_path, zip_path)
            .map_err(|e| format!("finalize zip {}: {e}", zip_path.display()))?;

        Ok(cd_records.len())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

fn should_store_extension(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
}

fn collect_pack_files(
    root: &Path,
    prefix: &Path,
    exclusions: &[PathBuf],
    out: &mut Vec<String>,
) -> Result<(), String> {
    let dir = root.join(prefix);
    let entries = fs::read_dir(&dir)
        .map_err(|e| format!("read dir {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') || name_str.eq_ignore_ascii_case("Thumbs.db") {
            continue;
        }
        let rel_path = if prefix.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            prefix.join(&name)
        };
        let path = entry.path();
        if path.is_dir() {
            collect_pack_files(root, &rel_path, exclusions, out)?;
        } else if path.is_file() {
            let lower = name_str.to_ascii_lowercase();
            if (name_str.starts_with("preview_") && lower.ends_with(".png"))
                || lower.ends_with(".zip.tmp")
                || lower.ends_with(".tmp")
            {
                continue;
            }
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if exclusions.iter().any(|ex| {
                if ex == &path || ex == &canon {
                    return true;
                }
                #[cfg(windows)]
                {
                    let ex_s = ex.to_string_lossy();
                    return ex_s.eq_ignore_ascii_case(&path.to_string_lossy())
                        || ex_s.eq_ignore_ascii_case(&canon.to_string_lossy());
                }
                #[cfg(not(windows))]
                false
            }) {
                continue;
            }
            let rel_fwd = rel_path.to_string_lossy().replace('\\', "/");
            out.push(rel_fwd);
        }
    }
    Ok(())
}

fn parse_eocd(tail: &[u8], file_len: u64) -> Result<(u64, u64), String> {
    if tail.len() < EOCD_MIN_LEN {
        return Err("missing zip end-of-central-directory record".to_string());
    }
    for i in (0..=tail.len() - EOCD_MIN_LEN).rev() {
        if tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let comment_len = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
            if i + EOCD_MIN_LEN + comment_len != tail.len() {
                continue;
            }
            let disk_no = u16::from_le_bytes([tail[i + 4], tail[i + 5]]);
            let cd_disk = u16::from_le_bytes([tail[i + 6], tail[i + 7]]);
            if disk_no != 0 || cd_disk != 0 {
                return Err("multi-disk zip archives are not supported".to_string());
            }
            let entry_count = u16::from_le_bytes([tail[i + 10], tail[i + 11]]);
            let cd_size = u32::from_le_bytes([tail[i + 12], tail[i + 13], tail[i + 14], tail[i + 15]]);
            let cd_offset =
                u32::from_le_bytes([tail[i + 16], tail[i + 17], tail[i + 18], tail[i + 19]]);
            if entry_count == u16::MAX || cd_size == u32::MAX || cd_offset == u32::MAX {
                return Err("Zip64 archives are not supported".to_string());
            }
            if (cd_offset as u64) > file_len {
                return Err("zip central directory offset exceeds file length".to_string());
            }
            return Ok((cd_offset as u64, cd_size as u64));
        }
    }
    Err("invalid zip archive: EOCD signature not found".to_string())
}

fn parse_central_directory(cd: &[u8], file_len: u64) -> Result<HashMap<String, ZipEntryMeta>, String> {
    let mut raw_entries: Vec<(String, ZipEntryMeta)> = Vec::new();
    let mut pos = 0usize;
    while pos < cd.len() {
        if pos + 46 > cd.len() {
            return Err("truncated zip central directory header".to_string());
        }
        if cd[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err("invalid zip central directory signature".to_string());
        }
        let compression_method = u16::from_le_bytes([cd[pos + 10], cd[pos + 11]]);
        let crc32 = u32::from_le_bytes([cd[pos + 16], cd[pos + 17], cd[pos + 18], cd[pos + 19]]);
        let compressed_size =
            u32::from_le_bytes([cd[pos + 20], cd[pos + 21], cd[pos + 22], cd[pos + 23]]) as u64;
        let uncompressed_size =
            u32::from_le_bytes([cd[pos + 24], cd[pos + 25], cd[pos + 26], cd[pos + 27]]) as u64;
        let name_len = u16::from_le_bytes([cd[pos + 28], cd[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([cd[pos + 30], cd[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([cd[pos + 32], cd[pos + 33]]) as usize;
        let external_attrs =
            u32::from_le_bytes([cd[pos + 38], cd[pos + 39], cd[pos + 40], cd[pos + 41]]);
        let local_header_offset =
            u32::from_le_bytes([cd[pos + 42], cd[pos + 43], cd[pos + 44], cd[pos + 45]]) as u64;

        let name_start = pos + 46;
        let next_pos = name_start + name_len + extra_len + comment_len;
        if next_pos > cd.len() {
            return Err("truncated zip central directory entry".to_string());
        }
        if compressed_size == u32::MAX as u64
            || uncompressed_size == u32::MAX as u64
            || local_header_offset == u32::MAX as u64
        {
            return Err("Zip64 entry records are not supported".to_string());
        }

        let raw_name = String::from_utf8_lossy(&cd[name_start..name_start + name_len]);
        let is_dir = raw_name.ends_with('/') || raw_name.ends_with('\\') || (external_attrs & 0x10) != 0;
        if let Some(norm) = normalize_zip_entry_name(&raw_name, is_dir)? {
            if norm.starts_with("__MACOSX/") || norm == "__MACOSX" {
                pos = next_pos;
                continue;
            }
            if local_header_offset + 30 > file_len {
                return Err(format!("zip local header out of bounds for {norm}"));
            }
            raw_entries.push((
                norm,
                ZipEntryMeta {
                    compression_method,
                    crc32,
                    compressed_size,
                    uncompressed_size,
                    local_header_offset,
                },
            ));
        }
        pos = next_pos;
    }

    // Automatically strip a single top-level wrapper folder (common when users zip a folder from Explorer)
    let has_root_manifest = raw_entries
        .iter()
        .any(|(k, _)| k == "pack.toml" || k == "rig.toml");
    let wrapper_prefix = if has_root_manifest || raw_entries.is_empty() {
        None
    } else {
        let top_segments: BTreeSet<&str> = raw_entries
            .iter()
            .filter_map(|(k, _)| k.split_once('/').map(|(top, _)| top))
            .collect();
        if top_segments.len() == 1 && raw_entries.iter().all(|(k, _)| k.contains('/')) {
            let prefix = *top_segments.iter().next().unwrap();
            let has_inner_manifest = raw_entries.iter().any(|(k, _)| {
                k == &format!("{prefix}/pack.toml") || k == &format!("{prefix}/rig.toml")
            });
            if has_inner_manifest {
                Some(format!("{prefix}/"))
            } else {
                None
            }
        } else {
            None
        }
    };

    let mut entries = HashMap::with_capacity(raw_entries.len());
    for (k, meta) in raw_entries {
        let final_key = if let Some(prefix) = &wrapper_prefix {
            k.strip_prefix(prefix).unwrap_or(&k).to_string()
        } else {
            k
        };
        if !final_key.is_empty() {
            entries.insert(final_key, meta);
        }
    }
    Ok(entries)
}

fn parse_local_header(lfh: &[u8]) -> Result<(usize, usize), String> {
    if lfh.len() < 30 || lfh[0..4] != [0x50, 0x4b, 0x03, 0x04] {
        return Err("invalid zip local file header signature".to_string());
    }
    let name_len = u16::from_le_bytes([lfh[26], lfh[27]]) as usize;
    let extra_len = u16::from_le_bytes([lfh[28], lfh[29]]) as usize;
    Ok((name_len, extra_len))
}

fn normalize_zip_entry_name(raw: &str, is_dir: bool) -> Result<Option<String>, String> {
    if raw.contains('\0') {
        return Err(format!("zip entry contains NUL byte: {raw:?}"));
    }
    let replaced = raw.replace('\\', "/");
    if replaced.starts_with('/') {
        return Err(format!("zip entry uses absolute path: {raw}"));
    }
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(format!("zip entry contains parent path traversal: {raw}"));
        }
        if parts.is_empty() && seg.len() >= 2 && seg.as_bytes()[1] == b':' {
            return Err(format!("zip entry contains drive prefix: {raw}"));
        }
        parts.push(seg);
    }
    if parts.is_empty() || is_dir {
        return Ok(None);
    }
    Ok(Some(parts.join("/")))
}

fn normalize_rel_lookup(rel: &str) -> Result<String, String> {
    normalize_zip_entry_name(rel, false)?
        .ok_or_else(|| format!("empty relative pack path: {rel:?}"))
}

fn join_safe_rel(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let norm = normalize_rel_lookup(rel)?;
    let mut out = root.to_path_buf();
    for seg in norm.split('/') {
        out.push(seg);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn build_test_zip(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
    let mut out = Vec::new();
    struct CdItem {
        name: Vec<u8>,
        method: u16,
        crc: u32,
        comp_len: u32,
        raw_len: u32,
        offset: u32,
    }
    let mut cd = Vec::new();
    for (name, data, method) in entries {
        let crc = crc32fast::hash(data);
        let payload = if *method == 8 {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).unwrap();
            enc.finish().unwrap()
        } else {
            data.to_vec()
        };
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes().to_vec();
        let mut lfh = [0u8; 30];
        lfh[0..4].copy_from_slice(&0x0403_4b50u32.to_le_bytes());
        lfh[4..6].copy_from_slice(&20u16.to_le_bytes());
        lfh[6..8].copy_from_slice(&0x0800u16.to_le_bytes());
        lfh[8..10].copy_from_slice(&method.to_le_bytes());
        lfh[14..18].copy_from_slice(&crc.to_le_bytes());
        lfh[18..22].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        lfh[22..26].copy_from_slice(&(data.len() as u32).to_le_bytes());
        lfh[26..28].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&lfh);
        out.extend_from_slice(&name_bytes);
        out.extend_from_slice(&payload);
        cd.push(CdItem {
            name: name_bytes,
            method: *method,
            crc,
            comp_len: payload.len() as u32,
            raw_len: data.len() as u32,
            offset,
        });
    }
    let cd_offset = out.len() as u32;
    for rec in &cd {
        let mut cdh = [0u8; 46];
        cdh[0..4].copy_from_slice(&0x0201_4b50u32.to_le_bytes());
        cdh[4..6].copy_from_slice(&20u16.to_le_bytes());
        cdh[6..8].copy_from_slice(&20u16.to_le_bytes());
        cdh[8..10].copy_from_slice(&0x0800u16.to_le_bytes());
        cdh[10..12].copy_from_slice(&rec.method.to_le_bytes());
        cdh[16..20].copy_from_slice(&rec.crc.to_le_bytes());
        cdh[20..24].copy_from_slice(&rec.comp_len.to_le_bytes());
        cdh[24..28].copy_from_slice(&rec.raw_len.to_le_bytes());
        cdh[28..30].copy_from_slice(&(rec.name.len() as u16).to_le_bytes());
        cdh[42..46].copy_from_slice(&rec.offset.to_le_bytes());
        out.extend_from_slice(&cdh);
        out.extend_from_slice(&rec.name);
    }
    let cd_size = (out.len() as u32) - cd_offset;
    let count = cd.len() as u16;
    let mut eocd = [0u8; 22];
    eocd[0..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
    eocd[8..10].copy_from_slice(&count.to_le_bytes());
    eocd[10..12].copy_from_slice(&count.to_le_bytes());
    eocd[12..16].copy_from_slice(&cd_size.to_le_bytes());
    eocd[16..20].copy_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&eocd);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_pack_source_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn zip_pack_roundtrip_store_and_deflate_with_crc_check() {
        let dir = temp_dir("roundtrip");
        let ui_dir = dir.join("ui");
        fs::create_dir_all(&ui_dir).unwrap();
        let pack_toml = "id = \"test-zip\"\nname = \"Test\"\nauthor = \"A\"\nversion = \"1\"\nrig = \"rig.toml\"\ndialogue = \"dialogue/d.toml\"\nicon = \"icon.png\"\n";
        let png_bytes = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        fs::write(dir.join("pack.toml"), pack_toml).unwrap();
        fs::write(dir.join("rig.toml"), "version = 1\n").unwrap();
        fs::write(dir.join("icon.png"), &png_bytes).unwrap();
        fs::write(ui_dir.join("preview_ignored.png"), &png_bytes).unwrap();
        fs::write(dir.join("preview_hud.png"), &png_bytes).unwrap();

        let zip_path = dir.with_extension("zip");
        let count = write_dir_to_zip(&dir, &zip_path).unwrap();
        assert_eq!(count, 3, "preview_*.png files should be skipped");

        let src = PackSource::open(&zip_path).unwrap();
        assert!(src.is_zip());
        assert_eq!(src.read_to_string("pack.toml").unwrap(), pack_toml);
        assert_eq!(src.read_bytes("icon.png").unwrap(), png_bytes);
        assert!(!src.exists("preview_hud.png"));

        // Corrupt CRC inside a cloned zip buffer and verify detection
        let mut bad_bytes = fs::read(&zip_path).unwrap();
        // Flip a byte in the Central Directory / payload (first LFH name/data region)
        let idx = bad_bytes
            .windows(png_bytes.len())
            .position(|w| w == png_bytes.as_slice())
            .unwrap();
        bad_bytes[idx + 9] ^= 0xFF;
        let corrupted = PackSource::from_zip_bytes(zip_path.clone(), bad_bytes).unwrap();
        let err = corrupted.read_bytes("icon.png").unwrap_err();
        assert!(err.contains("CRC32"), "expected CRC32 mismatch, got: {err}");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&zip_path);
    }

    #[test]
    fn zip_reader_strips_single_top_level_wrapper_folder() {
        let zip_bytes = build_test_zip(&[
            ("my-pack/pack.toml", b"id = \"wrapped\"\nname = \"W\"\nauthor = \"A\"\nversion = \"1\"\nrig = \"rig.toml\"\ndialogue = \"d.toml\"\nicon = \"icon.png\"\n", 8),
            ("my-pack/dialogue/zh.toml", b"test = \"ok\"\n", 8),
        ]);
        let src = PackSource::from_zip_bytes(PathBuf::from("wrapped.zip"), zip_bytes).unwrap();
        assert!(src.exists("pack.toml"));
        assert_eq!(src.read_to_string("dialogue/zh.toml").unwrap(), "test = \"ok\"\n");
    }

    #[test]
    fn zip_reader_rejects_path_traversal() {
        let zip_bytes = build_test_zip(&[("../evil.txt", b"boom", 0)]);
        let err = ZipIndex::from_bytes(zip_bytes).unwrap_err();
        assert!(err.contains("traversal"), "expected traversal error, got: {err}");
    }

    #[test]
    fn write_dir_to_zip_inside_src_dir_skips_self_and_tmp_and_replaces() {
        let dir = temp_dir("self_target");
        fs::write(
            dir.join("pack.toml"),
            "id = \"self\"\nname = \"S\"\nauthor = \"A\"\nversion = \"1\"\nrig = \"rig.toml\"\nicon = \"icon.png\"\n",
        )
        .unwrap();
        fs::write(dir.join("rig.toml"), "version = 1\n").unwrap();
        fs::write(dir.join("stale.tmp"), "ignore").unwrap();
        fs::write(dir.join("old.zip.tmp"), "ignore").unwrap();
        let zip_path = dir.join("self.zip");
        fs::write(&zip_path, b"old bytes").unwrap();

        let count = write_dir_to_zip(&dir, &zip_path).unwrap();
        assert_eq!(count, 2, "must exclude self.zip and *.tmp files");

        let src = PackSource::open(&zip_path).unwrap();
        assert!(src.exists("pack.toml"));
        assert!(src.exists("rig.toml"));
        assert!(!src.exists("self.zip"));
        assert!(!src.exists("stale.tmp"));
        assert!(!src.exists("old.zip.tmp"));

        let _ = fs::remove_dir_all(&dir);
    }
}
