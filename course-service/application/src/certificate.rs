//! 教师证书库用例：上传、分类、改名、删除、读取原文件。

use std::sync::Arc;

use chrono::Utc;
use domain::certificate::{
    ensure_supported, normalize_category, title_from_file, TeacherCertificate,
};
use domain::error::{DomainError, DomainResult};
use domain::file::RelativePath;
use domain::ports::FileStore;
use domain::repository::CertificateRepository;
use domain::user::TeacherAccount;

pub const MAX_CERTIFICATES: i64 = 300;

pub struct CertificateService {
    certificates: Arc<dyn CertificateRepository>,
    store: Arc<dyn FileStore>,
}

pub struct CertificateUpload {
    pub file_name: String,
    pub bytes: bytes::Bytes,
    pub title: Option<String>,
    pub category: Option<String>,
}

impl CertificateService {
    pub fn new(certificates: Arc<dyn CertificateRepository>, store: Arc<dyn FileStore>) -> Self {
        Self {
            certificates,
            store,
        }
    }

    pub async fn list(&self, teacher: &TeacherAccount) -> DomainResult<Vec<TeacherCertificate>> {
        self.certificates
            .list_by_teacher(teacher.id.as_str(), MAX_CERTIFICATES)
            .await
    }

    pub async fn upload(
        &self,
        teacher: &TeacherAccount,
        cmd: CertificateUpload,
    ) -> DomainResult<TeacherCertificate> {
        if cmd.bytes.is_empty() {
            return Err(DomainError::invalid("上传的证书文件是空的"));
        }
        if cmd.bytes.len() as i64 > TeacherCertificate::MAX_FILE_BYTES {
            return Err(DomainError::invalid("证书文件太大（上限 20MB）"));
        }
        ensure_supported(&cmd.file_name)?;
        let title = cmd
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| title_from_file(&cmd.file_name));
        let category = normalize_category(cmd.category.as_deref().unwrap_or(""))?;
        let existing = self.list(teacher).await?;
        if existing.len() as i64 >= MAX_CERTIFICATES {
            return Err(DomainError::invalid(format!(
                "证书数量已达上限（{MAX_CERTIFICATES} 份），请先删除一些再上传"
            )));
        }

        let now = Utc::now();
        let mut cert = TeacherCertificate {
            id: uuid::Uuid::new_v4().simple().to_string(),
            teacher_id: teacher.id.as_str().to_string(),
            title,
            category,
            original_name: cmd.file_name.clone(),
            stored_path: String::new(),
            size: cmd.bytes.len() as i64,
            created_at: now,
            updated_at: now,
        };
        cert.validate()?;

        let stored = self
            .store
            .put_teacher_asset(
                &teacher.id,
                "certificates",
                &cert.original_name,
                cmd.bytes.clone(),
            )
            .await?;
        cert.stored_path = stored.relative_path.as_str().to_string();

        if let Err(e) = self.certificates.insert(&cert).await {
            // 同内容可能已被旧证书引用（存储层按 sha256 去重），不能误删共用文件。
            let shared = existing.iter().any(|c| c.stored_path == cert.stored_path);
            if !shared {
                let _ = self.store.remove(&stored.relative_path).await;
            }
            return Err(e);
        }
        Ok(cert)
    }

    /// 改证书名称 / 分类；保留原文件。
    pub async fn update_meta(
        &self,
        teacher: &TeacherAccount,
        id: &str,
        title: Option<String>,
        category: Option<String>,
    ) -> DomainResult<TeacherCertificate> {
        let old = self
            .certificates
            .find(id, teacher.id.as_str())
            .await?
            .ok_or(DomainError::NotFound)?;
        let new_title = title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| old.title.clone());
        let new_category = match category {
            Some(raw) => normalize_category(&raw)?,
            None => old.category.clone(),
        };
        let mut updated = old.clone();
        updated.title = new_title;
        updated.category = new_category;
        updated.updated_at = Utc::now();
        updated.validate()?;
        if !self
            .certificates
            .update_meta(
                id,
                teacher.id.as_str(),
                &updated.title,
                &updated.category,
                updated.updated_at,
            )
            .await?
        {
            return Err(DomainError::NotFound);
        }
        Ok(updated)
    }

    pub async fn delete(&self, teacher: &TeacherAccount, id: &str) -> DomainResult<()> {
        let cert = self
            .certificates
            .find(id, teacher.id.as_str())
            .await?
            .ok_or(DomainError::NotFound)?;
        // 存储层会按内容去重：多个证书记录可能共用同一物理文件。
        let all = self.list(teacher).await?;
        let shared = all
            .iter()
            .any(|c| c.id != cert.id && c.stored_path == cert.stored_path);
        if !self.certificates.delete(id, teacher.id.as_str()).await? {
            return Err(DomainError::NotFound);
        }
        if cert.has_file() && !shared {
            if let Ok(rel) = RelativePath::new(&cert.stored_path) {
                let _ = self.store.remove(&rel).await;
            }
        }
        Ok(())
    }

    pub async fn content(
        &self,
        teacher: &TeacherAccount,
        id: &str,
    ) -> DomainResult<(TeacherCertificate, Vec<u8>)> {
        let cert = self
            .certificates
            .find(id, teacher.id.as_str())
            .await?
            .ok_or(DomainError::NotFound)?;
        if !cert.has_file() {
            return Err(DomainError::NotFound);
        }
        let bytes = self
            .store
            .read(&RelativePath::new(&cert.stored_path)?)
            .await?;
        Ok((cert, bytes))
    }
}
