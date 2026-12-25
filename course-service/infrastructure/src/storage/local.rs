use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::pin::pin;

use async_trait::async_trait;
use domain::course::CourseId;
use domain::error::{DomainError, DomainResult};
use domain::file::{CourseFile, RelativePath};
use domain::ports::{FileStore, StoredObject};
use domain::user::UserId;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::fs;
use tokio::io::{AsyncWriteExt, BufWriter};

/// 本地磁盘存储，落盘规则：
///   UPLOAD_ROOT/teachers/<教师工号>/courses/<课程编号>/<sha16>_<原文件名>[.gz]
///
/// 三个省空间的手段：
/// 1) 按教师/课程分目录：每位教师、每门课各自一个文件夹，便于备份与迁移；
/// 2) 内容去重：同一课程内相同 SHA-256 的内容只落一份（文件名前缀就是指纹）；
/// 3) 按类型压缩：文本/代码类课件 gzip 落盘，读取时自动解压。
///
/// 数据库里始终只保存相对路径，换机器只改 UPLOAD_ROOT。
pub struct LocalFileStore {
    root: PathBuf,
    temp_dir: PathBuf,
}

struct PublishTarget<'a> {
    dir: &'a Path,
    teacher: &'a UserId,
    course: &'a CourseId,
    scope: Option<&'a str>,
}

/// 会尝试 gzip 的扩展名（pdf/图片/视频/zip/docx 本身已压缩，再压没收益）
const COMPRESSIBLE_EXTS: &[&str] = &[
    "txt", "md", "csv", "json", "log", "html", "htm", "css", "js", "xml", "yml", "yaml", "pro",
    "py", "java", "c", "cpp", "h", "sql", "rs", "go", "ts",
];

/// 解压上限与单文件上传上限一致，防止小体积 gzip 炸弹把小文件撑成超大内存。
const MAX_UNCOMPRESSED_BYTES: u64 = 300 * 1024 * 1024;

impl LocalFileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let temp_dir = std::env::temp_dir();
        Self { root, temp_dir }
    }

    pub fn with_temp_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.temp_dir = dir.into();
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 相对路径 → 绝对路径（相对路径已保证不含 ..，这里再兜一层）
    pub fn absolute(&self, rel: &RelativePath) -> DomainResult<PathBuf> {
        let joined = self
            .root
            .join(rel.as_str().replace('/', std::path::MAIN_SEPARATOR_STR));
        if !joined.starts_with(&self.root) {
            return Err(DomainError::invalid("文件路径越界"));
        }
        Ok(joined)
    }

    fn course_dir(&self, teacher: &UserId, course: &CourseId) -> PathBuf {
        self.root
            .join("teachers")
            .join(teacher.as_str())
            .join("courses")
            .join(course.as_str())
    }

    fn teacher_asset_dir(&self, teacher: &UserId, scope: &str) -> DomainResult<PathBuf> {
        let scope = scope.trim();
        if scope.is_empty()
            || !scope
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(DomainError::invalid("资产目录不合法"));
        }
        Ok(self
            .root
            .join("teachers")
            .join(teacher.as_str())
            .join(scope))
    }

    fn asset_rel_of(teacher: &UserId, scope: &str, name: &str) -> DomainResult<RelativePath> {
        RelativePath::new(&format!("teachers/{}/{}/{}", teacher.as_str(), scope, name))
    }

    fn should_compress_name(name: &str) -> bool {
        let ext = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        COMPRESSIBLE_EXTS.contains(&ext.as_str())
    }

    fn should_compress(name: &str, bytes: &[u8]) -> bool {
        bytes.len() >= 1024 && Self::should_compress_name(name)
    }

    fn safe_upload_name(name: &str) -> DomainResult<String> {
        let safe = CourseFile::safe_name(name)?;
        // 用户自己传的 .gz 不是服务端压缩产物，改后缀避免 read() 误当内部 gzip 解压。
        Ok(if safe.to_ascii_lowercase().ends_with(".gz") {
            format!("{safe}.upload")
        } else {
            safe
        })
    }

    async fn publish_spooled(
        &self,
        target: PublishTarget<'_>,
        safe: &str,
        spooled: &Path,
        hash: String,
        size: u64,
    ) -> DomainResult<StoredObject> {
        let PublishTarget {
            dir,
            teacher,
            course,
            scope,
        } = target;
        let prefix = &hash[..16];
        let rel_of = |name: &str| match scope {
            Some(scope) => Self::asset_rel_of(teacher, scope, name),
            None => Self::rel_of(teacher, course, name),
        };
        if let Ok(mut entries) = fs::read_dir(dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with(prefix) {
                    let stored_size = fs::metadata(entry.path())
                        .await
                        .map(|m| m.len() as i64)
                        .unwrap_or(size as i64);
                    let relative_path = rel_of(&name)?;
                    // 同名同指纹条目可能是别的并发上传尚未完成写入，稍等并复核大小。
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    if let Ok(metadata) = fs::metadata(entry.path()).await {
                        if metadata.len() == size {
                            return Ok(StoredObject {
                                relative_path,
                                size: size as i64,
                                stored_size: metadata.len() as i64,
                                compressed: name.ends_with(".gz"),
                                sha256: hash,
                            });
                        }
                    }
                    return Ok(StoredObject {
                        relative_path,
                        size: size as i64,
                        stored_size,
                        compressed: name.ends_with(".gz"),
                        sha256: hash,
                    });
                }
            }
        }
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let compressed_target = dir.join(format!(".{nonce}.gz.tmp"));
        let (compressed, compressed_size) =
            Self::compress_spooled(spooled, &compressed_target, safe).await?;
        let stored_name = format!("{prefix}_{safe}{}", if compressed { ".gz" } else { "" });
        let published = dir.join(&stored_name);
        let source = if compressed {
            &compressed_target
        } else {
            spooled
        };
        // 同内容并发发布时，后到者复用已发布路径，不覆盖先完成的数据。
        match fs::hard_link(source, &published).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) if !compressed => {
                // 跨文件系统或共享卷不支持硬链接时退化为流式复制，仍不整文件读入内存。
                let mut input = fs::File::open(source)
                    .await
                    .map_err(|e| DomainError::internal(format!("读取上传临时文件失败：{e}")))?;
                let mut output = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&published)
                    .await
                    .map_err(|e| DomainError::internal(format!("写文件失败：{e}")))?;
                if let Err(copy_err) = tokio::io::copy(&mut input, &mut output).await {
                    drop(output);
                    let _ = fs::remove_file(&published).await;
                    return Err(DomainError::internal(format!("写文件失败：{copy_err}")));
                }
                output
                    .flush()
                    .await
                    .map_err(|e| DomainError::internal(format!("写文件失败：{e}")))?;
            }
            Err(e) => return Err(DomainError::internal(format!("写文件失败：{e}"))),
        }
        let _ = fs::remove_file(&compressed_target).await;
        let stored_size = if compressed {
            compressed_size as i64
        } else {
            size as i64
        };
        let relative_path = rel_of(&stored_name)?;
        Ok(StoredObject {
            relative_path,
            size: size as i64,
            stored_size,
            compressed,
            sha256: hash,
        })
    }

    fn rel_of(teacher: &UserId, course: &CourseId, name: &str) -> DomainResult<RelativePath> {
        RelativePath::new(&format!(
            "teachers/{}/courses/{}/{}",
            teacher.as_str(),
            course.as_str(),
            name
        ))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn gzip(bytes: &[u8]) -> DomainResult<Vec<u8>> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(bytes)
        .map_err(|e| DomainError::internal(format!("压缩失败：{e}")))?;
    enc.finish()
        .map_err(|e| DomainError::internal(format!("压缩失败：{e}")))
}

fn gunzip(bytes: &[u8]) -> DomainResult<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(MAX_UNCOMPRESSED_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| DomainError::internal(format!("解压失败：{e}")))?;
    if out.len() as u64 > MAX_UNCOMPRESSED_BYTES {
        return Err(DomainError::invalid("解压后文件超过 300MB，已拒绝"));
    }
    Ok(out)
}

/// 原始流先落到唯一临时文件并边写边算 SHA-256；失败/超限/空文件时删除临时文件。
/// 临时文件不发布到业务目录，因此不会产生可访问的“半个文件”。
async fn spool_stream(
    temp_dir: &Path,
    body: futures_util::stream::BoxStream<'_, std::result::Result<bytes::Bytes, DomainError>>,
    max_bytes: u64,
) -> DomainResult<(PathBuf, String, u64)> {
    if max_bytes == 0 || max_bytes > MAX_UNCOMPRESSED_BYTES {
        return Err(DomainError::invalid("上传大小上限不合法"));
    }
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    fs::create_dir_all(temp_dir)
        .await
        .map_err(|e| DomainError::internal(format!("创建上传临时目录失败：{e}")))?;
    let path = temp_dir.join(format!("web2-upload-{nonce}.part"));
    let result = async {
        let file = fs::File::create(&path)
            .await
            .map_err(|e| DomainError::internal(format!("创建上传临时文件失败：{e}")))?;
        let mut writer = BufWriter::new(file);
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        let mut stream = pin!(body);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            if chunk.is_empty() {
                continue;
            }
            size = size
                .checked_add(chunk.len() as u64)
                .ok_or_else(|| DomainError::invalid("文件太大（上限 300MB）"))?;
            if size > max_bytes {
                return Err(DomainError::invalid("文件太大（上限 300MB）"));
            }
            hasher.update(&chunk);
            writer
                .write_all(&chunk)
                .await
                .map_err(|e| DomainError::internal(format!("写入上传临时文件失败：{e}")))?;
        }
        if size == 0 {
            return Err(DomainError::invalid("上传的文件是空的"));
        }
        writer
            .flush()
            .await
            .map_err(|e| DomainError::internal(format!("提交上传临时文件失败：{e}")))?;
        Ok((format!("{:x}", hasher.finalize()), size))
    }
    .await;
    match result {
        Ok((hash, size)) => Ok((path, hash, size)),
        Err(err) => {
            let _ = fs::remove_file(&path).await;
            Err(err)
        }
    }
}

/// 在阻塞线程中读临时文件：压缩时边读边写目标文件，不构建第二个完整内存副本。
/// 只有压缩率达到 10% 才保留 gzip，否则删除目标并返回原文。
impl LocalFileStore {
    async fn compress_spooled(
        source: &Path,
        target: &Path,
        safe_name: &str,
    ) -> DomainResult<(bool, u64)> {
        let source = source.to_path_buf();
        let target = target.to_path_buf();
        let compressible = Self::should_compress_name(safe_name);
        tokio::task::spawn_blocking(move || {
            if !compressible {
                return Ok((false, 0));
            }
            let input = std::fs::File::open(&source)
                .map_err(|e| DomainError::internal(format!("读取上传临时文件失败：{e}")))?;
            let output = std::fs::File::create(&target)
                .map_err(|e| DomainError::internal(format!("创建压缩文件失败：{e}")))?;
            let mut encoder = flate2::write::GzEncoder::new(output, flate2::Compression::default());
            let mut reader = input.take(MAX_UNCOMPRESSED_BYTES + 1);
            let copied = std::io::copy(&mut reader, &mut encoder)
                .map_err(|e| DomainError::internal(format!("压缩失败：{e}")))?;
            if copied > MAX_UNCOMPRESSED_BYTES {
                return Err(DomainError::invalid("文件太大（上限 300MB）"));
            }
            encoder
                .finish()
                .map_err(|e| DomainError::internal(format!("完成压缩失败：{e}")))?;
            let compressed_size = std::fs::metadata(&target)
                .map_err(|e| DomainError::internal(format!("读取压缩文件失败：{e}")))?
                .len();
            Ok((compressed_size * 10 < copied * 9, compressed_size))
        })
        .await
        .map_err(block_err)?
    }
}

/// spawn_blocking 的 JoinError 统一转领域错误。
/// 哈希/gzip/解压都是 CPU 密集活，挪到阻塞线程池，不占 async worker：
/// 大文件上传时原来同步压缩会把整个 worker 卡住，其他请求全跟着排队。
fn block_err(e: tokio::task::JoinError) -> DomainError {
    DomainError::internal(format!("后台任务失败：{e}"))
}

#[async_trait]
impl FileStore for LocalFileStore {
    async fn put_stream<'a>(
        &self,
        teacher: &UserId,
        course: &CourseId,
        original_name: &str,
        body: futures_util::stream::BoxStream<'a, std::result::Result<bytes::Bytes, DomainError>>,
    ) -> DomainResult<StoredObject> {
        let dir = self.course_dir(teacher, course);
        fs::create_dir_all(&dir)
            .await
            .map_err(|e| DomainError::internal(format!("创建目录失败：{e}")))?;
        let safe = Self::safe_upload_name(original_name)?;
        let (spooled, hash, size) =
            spool_stream(&self.temp_dir, body, MAX_UNCOMPRESSED_BYTES).await?;
        let result = self
            .publish_spooled(
                PublishTarget {
                    dir: &dir,
                    teacher,
                    course,
                    scope: None,
                },
                &safe,
                &spooled,
                hash,
                size,
            )
            .await;
        let _ = fs::remove_file(&spooled).await;
        result
    }

    async fn put_teacher_asset_stream<'a>(
        &self,
        teacher: &UserId,
        scope: &str,
        original_name: &str,
        body: futures_util::stream::BoxStream<'a, std::result::Result<bytes::Bytes, DomainError>>,
    ) -> DomainResult<StoredObject> {
        let dir = self.teacher_asset_dir(teacher, scope)?;
        fs::create_dir_all(&dir)
            .await
            .map_err(|e| DomainError::internal(format!("创建目录失败：{e}")))?;
        let safe = Self::safe_upload_name(original_name)?;
        let (spooled, hash, size) =
            spool_stream(&self.temp_dir, body, MAX_UNCOMPRESSED_BYTES).await?;
        let result = self
            .publish_spooled(
                PublishTarget {
                    dir: &dir,
                    teacher,
                    course: &CourseId::new("__asset__")?,
                    scope: Some(scope),
                },
                &safe,
                &spooled,
                hash,
                size,
            )
            .await;
        let _ = fs::remove_file(&spooled).await;
        result
    }

    async fn put(
        &self,
        teacher: &UserId,
        course: &CourseId,
        original_name: &str,
        bytes: bytes::Bytes,
    ) -> DomainResult<StoredObject> {
        let dir = self.course_dir(teacher, course);
        fs::create_dir_all(&dir)
            .await
            .map_err(|e| DomainError::internal(format!("创建目录失败：{e}")))?;

        let safe = CourseFile::safe_name(original_name)?;
        // 用户自己传的 .gz 不是服务端压缩产物，改后缀避免 read() 误当内部 gzip 解压。
        let safe = if safe.to_ascii_lowercase().ends_with(".gz") {
            format!("{safe}.upload")
        } else {
            safe
        };
        // Bytes::clone 是 O(1) 共享缓冲区，不复制内容
        let hb = bytes.clone();
        let hash = tokio::task::spawn_blocking(move || sha256_hex(&hb))
            .await
            .map_err(block_err)?;
        let prefix = hash[..16].to_string();
        let size = bytes.len() as i64;

        // ① 去重：同课程目录已有同指纹文件 → 直接复用，不重复占盘
        if let Ok(mut entries) = fs::read_dir(&dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with(&prefix) {
                    let stored_size = fs::metadata(entry.path())
                        .await
                        .map(|m| m.len() as i64)
                        .unwrap_or(size);
                    return Ok(StoredObject {
                        relative_path: Self::rel_of(teacher, course, &name)?,
                        size,
                        stored_size,
                        compressed: name.ends_with(".gz"),
                        sha256: hash,
                    });
                }
            }
        }

        // ② 压缩：文本/代码类 gzip；压不出效果就按原文落盘。
        // 这里直接把 bytes 移进 payload，不做 clone —— 之前那一份 300MB 的副本是白占内存
        let mut compressed = false;
        let payload = if Self::should_compress(&safe, &bytes) {
            let zb = bytes.clone();
            let zipped = tokio::task::spawn_blocking(move || gzip(&zb))
                .await
                .map_err(block_err)??;
            // 压不到 10% 就不值得多一层解压开销
            if zipped.len() * 10 < bytes.len() * 9 {
                compressed = true;
                // Bytes::from(Vec) 直接接管原缓冲区，不复制
                bytes::Bytes::from(zipped)
            } else {
                bytes
            }
        } else {
            bytes
        };

        let stored_name = format!("{prefix}_{safe}{}", if compressed { ".gz" } else { "" });
        let abs = dir.join(&stored_name);
        fs::write(&abs, &payload)
            .await
            .map_err(|e| DomainError::internal(format!("写文件失败：{e}")))?;

        Ok(StoredObject {
            relative_path: Self::rel_of(teacher, course, &stored_name)?,
            size,
            stored_size: payload.len() as i64,
            compressed,
            sha256: hash,
        })
    }

    async fn put_teacher_asset(
        &self,
        teacher: &UserId,
        scope: &str,
        original_name: &str,
        bytes: bytes::Bytes,
    ) -> DomainResult<StoredObject> {
        let dir = self.teacher_asset_dir(teacher, scope)?;
        fs::create_dir_all(&dir)
            .await
            .map_err(|e| DomainError::internal(format!("创建目录失败：{e}")))?;
        let safe = CourseFile::safe_name(original_name)?;
        let safe = if safe.to_ascii_lowercase().ends_with(".gz") {
            format!("{safe}.upload")
        } else {
            safe
        };
        // Bytes::clone 是 O(1) 共享缓冲区，不复制内容
        let hb = bytes.clone();
        let hash = tokio::task::spawn_blocking(move || sha256_hex(&hb))
            .await
            .map_err(block_err)?;
        let prefix = hash[..16].to_string();
        let size = bytes.len() as i64;

        if let Ok(mut entries) = fs::read_dir(&dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with(&prefix) {
                    let stored_size = fs::metadata(entry.path())
                        .await
                        .map(|m| m.len() as i64)
                        .unwrap_or(size);
                    return Ok(StoredObject {
                        relative_path: Self::asset_rel_of(teacher, scope, &name)?,
                        size,
                        stored_size,
                        compressed: name.ends_with(".gz"),
                        sha256: hash,
                    });
                }
            }
        }

        let mut compressed = false;
        let payload = if Self::should_compress(&safe, &bytes) {
            let zb = bytes.clone();
            let zipped = tokio::task::spawn_blocking(move || gzip(&zb))
                .await
                .map_err(block_err)??;
            if zipped.len() * 10 < bytes.len() * 9 {
                compressed = true;
                bytes::Bytes::from(zipped)
            } else {
                bytes
            }
        } else {
            bytes
        };
        let stored_name = format!("{prefix}_{safe}{}", if compressed { ".gz" } else { "" });
        fs::write(dir.join(&stored_name), &payload)
            .await
            .map_err(|e| DomainError::internal(format!("写文件失败：{e}")))?;
        Ok(StoredObject {
            relative_path: Self::asset_rel_of(teacher, scope, &stored_name)?,
            size,
            stored_size: payload.len() as i64,
            compressed,
            sha256: hash,
        })
    }

    async fn find_duplicate(
        &self,
        teacher: &UserId,
        course: &CourseId,
        sha256: &str,
    ) -> DomainResult<Option<RelativePath>> {
        let dir = self.course_dir(teacher, course);
        let prefix = &sha256[..16.min(sha256.len())];
        if let Ok(mut entries) = fs::read_dir(&dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with(prefix) {
                    return Ok(Some(Self::rel_of(teacher, course, &name)?));
                }
            }
        }
        Ok(None)
    }

    async fn read(&self, path: &RelativePath) -> DomainResult<Vec<u8>> {
        let abs = self.absolute(path)?;
        let bytes = fs::read(&abs).await.map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => DomainError::NotFound,
            _ => DomainError::internal(format!("读文件失败：{e}")),
        })?;
        if path.as_str().ends_with(".gz") {
            tokio::task::spawn_blocking(move || gunzip(&bytes))
                .await
                .map_err(block_err)?
        } else {
            Ok(bytes)
        }
    }

    fn local_file(&self, path: &RelativePath) -> Option<PathBuf> {
        // gz 存的是压缩态，不能直接把磁盘字节发出去，交给 read() 解压
        if path.as_str().ends_with(".gz") {
            return None;
        }
        self.absolute(path).ok()
    }

    async fn remove(&self, path: &RelativePath) -> DomainResult<()> {
        let abs = self.absolute(path)?;
        match fs::remove_file(&abs).await {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(DomainError::internal(format!("删除文件失败：{e}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "web2-storage-test-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn stream(
        chunks: Vec<Vec<u8>>,
    ) -> futures_util::stream::BoxStream<'static, std::result::Result<bytes::Bytes, DomainError>>
    {
        Box::pin(futures_util::stream::iter(
            chunks.into_iter().map(|c| Ok(bytes::Bytes::from(c))),
        ))
    }

    #[tokio::test]
    async fn streams_binary_without_loading_or_compressing_it() {
        let root = temp_dir("binary");
        let store = LocalFileStore::new(&root).with_temp_dir(root.join("tmp"));
        let teacher = UserId::new("teacher_stream_test").unwrap();
        let course = CourseId::new("course_stream_test").unwrap();
        let chunks = vec![
            vec![0u8; 64 * 1024],
            vec![1u8; 64 * 1024],
            vec![2u8; 32 * 1024],
        ];
        let expected: Vec<u8> = chunks.concat();
        let stored = store
            .put_stream(&teacher, &course, "video.bin", stream(chunks))
            .await
            .unwrap();
        assert_eq!(stored.size as usize, expected.len());
        assert!(!stored.compressed);
        assert_eq!(store.read(&stored.relative_path).await.unwrap(), expected);
        assert!(fs::read_dir(root.join("tmp"))
            .await
            .unwrap()
            .next_entry()
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn streams_text_through_disk_compression() {
        let root = temp_dir("text");
        let store = LocalFileStore::new(&root).with_temp_dir(root.join("tmp"));
        let teacher = UserId::new("teacher_stream_test").unwrap();
        let course = CourseId::new("course_stream_test").unwrap();
        let text = "streaming upload\n".repeat(8192);
        let stored = store
            .put_stream(
                &teacher,
                &course,
                "notes.txt",
                stream(vec![text.as_bytes().to_vec()]),
            )
            .await
            .unwrap();
        assert!(stored.compressed);
        assert!(stored.stored_size < stored.size);
        assert_eq!(
            store.read(&stored.relative_path).await.unwrap(),
            text.as_bytes()
        );
        let entries = fs::read_dir(root.join("tmp"))
            .await
            .unwrap()
            .next_entry()
            .await
            .unwrap()
            .is_none();
        assert!(entries);
    }

    #[tokio::test]
    async fn rejects_oversize_and_empty_streams_without_publishing() {
        let root = temp_dir("reject");
        let store = LocalFileStore::new(&root).with_temp_dir(root.join("tmp"));
        let teacher = UserId::new("teacher_stream_test").unwrap();
        let course = CourseId::new("course_stream_test").unwrap();
        let err = store
            .put_stream(&teacher, &course, "empty.txt", stream(vec![]))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("空"));
        // 直接用小上限验证分块累计，而不是依赖固定 300MB 测试数据。
        let err = spool_stream(&root.join("tmp"), stream(vec![vec![0u8; 8]]), 4)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("太大"));
        assert!(fs::read_dir(root.join("tmp"))
            .await
            .unwrap()
            .next_entry()
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn deduplicates_repeated_streamed_content() {
        let root = temp_dir("dedup");
        let store = LocalFileStore::new(&root).with_temp_dir(root.join("tmp"));
        let teacher = UserId::new("teacher_stream_test").unwrap();
        let course = CourseId::new("course_stream_test").unwrap();
        let first = store
            .put_stream(&teacher, &course, "a.txt", stream(vec![b"same".to_vec()]))
            .await
            .unwrap();
        let second = store
            .put_stream(&teacher, &course, "b.txt", stream(vec![b"same".to_vec()]))
            .await
            .unwrap();
        assert_eq!(first.relative_path.as_str(), second.relative_path.as_str());
        assert_eq!(first.sha256, second.sha256);
    }
}
