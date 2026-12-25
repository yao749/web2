//! ZIP 容器预算检查：xlsx/docx 都是 zip，压缩包可以很小但解压后极大。
//! 在交给 calamine / zip 解包之前先看中央目录里的“未压缩总大小”，
//! 超过预算直接拒绝，避免解析阶段把内存打爆。

use std::io::Cursor;

use domain::error::{DomainError, DomainResult};

pub(crate) fn ensure_zip_budget(
    bytes: &[u8],
    max_total_uncompressed: u64,
    max_entries: usize,
) -> DomainResult<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| DomainError::invalid("压缩容器损坏或不是有效的 zip"))?;
    if archive.len() > max_entries {
        return Err(DomainError::invalid("压缩包内文件条目过多"));
    }
    let mut total: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|_| DomainError::invalid("压缩包条目无法读取"))?;
        total = total.saturating_add(entry.size());
        if total > max_total_uncompressed {
            return Err(DomainError::invalid(
                "压缩包解压后体积超过安全上限，已拒绝解析",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_zip_bytes() {
        assert!(ensure_zip_budget(b"not a zip", 1024, 10).is_err());
    }

    #[test]
    fn rejects_zip_bomb_by_uncompressed_budget() {
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            w.start_file("word/document.xml", opts).unwrap();
            std::io::Write::write_all(&mut w, &vec![b'a'; 4 * 1024 * 1024]).unwrap();
            w.finish().unwrap();
        }
        // 4MB 全 a 压缩后很小，但未压缩总量超过 1MB 预算，必须拒绝。
        assert!(ensure_zip_budget(&buf, 1024 * 1024, 2048).is_err());
        assert!(ensure_zip_budget(&buf, 8 * 1024 * 1024, 2048).is_ok());
    }
}
