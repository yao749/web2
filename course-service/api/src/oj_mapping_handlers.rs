//! 管理员显式维护课程名册 ↔ OJ 身份、课程班级 ↔ OJ 班级映射。
//! 全部接口由实时 ADMIN 身份保护；这里只做参数解包与响应包装，
//! 业务校验、事务与审计都在应用层与仓储适配器内完成。
use crate::{error::ApiError, middleware::Admin, state::AppState};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct Search {
    #[serde(default)]
    pub keyword: String,
    #[serde(default)]
    pub offset: i64,
}
#[derive(Deserialize)]
pub struct Scope {
    pub course_class_id: String,
}
#[derive(Deserialize)]
pub struct StudentMap {
    pub roster_student_id: i64,
    pub oj_user_id: String,
}
#[derive(Deserialize)]
pub struct ClassMap {
    pub course_class_id: String,
    pub oj_class_id: i64,
}
#[derive(Deserialize)]
pub struct ConfirmSync {
    pub fingerprint: String,
}

pub async fn state(
    State(st): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(st.oj_mappings.state(&q.course_class_id).await?)))
}
pub async fn courses(State(st): State<AppState>, Admin(_): Admin) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(st.oj_mappings.course_classes().await?)))
}
pub async fn oj_users(
    State(st): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<Search>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        st.oj_mappings.oj_users(&q.keyword, q.offset).await?
    )))
}
pub async fn oj_classes(
    State(st): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<Search>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        st.oj_mappings.oj_classes(&q.keyword, q.offset).await?
    )))
}
pub async fn map_student(
    State(st): State<AppState>,
    Admin(actor): Admin,
    Json(q): Json<StudentMap>,
) -> Result<Json<Value>, ApiError> {
    st.oj_mappings
        .map_student(q.roster_student_id, Some(&q.oj_user_id), actor.id.as_str())
        .await?;
    Ok(Json(json!({"ok":true})))
}
pub async fn unmap_student(
    State(st): State<AppState>,
    Admin(actor): Admin,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    st.oj_mappings
        .map_student(id, None, actor.id.as_str())
        .await?;
    Ok(Json(
        json!({"ok":true,"note":"仅解除映射；班级成员须另行预览同步才变更"}),
    ))
}
pub async fn map_class(
    State(st): State<AppState>,
    Admin(actor): Admin,
    Json(q): Json<ClassMap>,
) -> Result<Json<Value>, ApiError> {
    st.oj_mappings
        .map_class(&q.course_class_id, Some(q.oj_class_id), actor.id.as_str())
        .await?;
    Ok(Json(json!({"ok":true})))
}
pub async fn unmap_class(
    State(st): State<AppState>,
    Admin(actor): Admin,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    st.oj_mappings
        .map_class(&id, None, actor.id.as_str())
        .await?;
    Ok(Json(
        json!({"ok":true,"note":"仅解除映射；请另行预览同步旧班级成员清理"}),
    ))
}
pub async fn preview(
    State(st): State<AppState>,
    Admin(_): Admin,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({"preview":st.oj_mappings.preview(&id).await?})))
}
pub async fn sync(
    State(st): State<AppState>,
    Admin(actor): Admin,
    Path(id): Path<String>,
    Json(q): Json<ConfirmSync>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"result":st.oj_mappings.sync(&id,&q.fingerprint,actor.id.as_str()).await?,"note":"沿用 OJ class_student 成员；不更改 exam_class、考试、提交和成绩记录"}),
    ))
}
