//! OJ 映射用例的持久化端口；事务边界由适配器实现保证。
use async_trait::async_trait;

use crate::{
    error::DomainResult,
    oj_mapping::{CourseClassList, MappingState, OjClassPage, OjUserPage, SyncPreview},
};

#[async_trait]
pub trait OjMappingRepository: Send + Sync {
    async fn state(&self, course_class_id: &str) -> DomainResult<MappingState>;
    async fn course_classes(&self) -> DomainResult<CourseClassList>;
    async fn oj_users(&self, keyword: &str, offset: i64) -> DomainResult<OjUserPage>;
    async fn oj_classes(&self, keyword: &str, offset: i64) -> DomainResult<OjClassPage>;
    /// 建立或解除一名名册学生的 OJ 身份映射并同事务写审计。
    async fn map_student(
        &self,
        roster_id: i64,
        oj_id: Option<&str>,
        actor: &str,
    ) -> DomainResult<()>;
    /// 建立或解除一个课程班级的 OJ 班级映射并同事务写审计。
    async fn map_class(&self, course_id: &str, oj_id: Option<i64>, actor: &str)
        -> DomainResult<()>;
    /// 只读生成安全同步计划，不更改 OJ 成员。
    async fn preview(&self, course_id: &str) -> DomainResult<SyncPreview>;
    /// 比较当前数据与确认时指纹；变化时拒绝并要求重新预览。
    async fn sync(
        &self,
        course_id: &str,
        fingerprint: &str,
        actor: &str,
    ) -> DomainResult<SyncPreview>;
}
