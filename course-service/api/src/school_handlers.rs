use crate::{error::ApiError, middleware::Teacher, state::AppState};
use application::school_membership::{ChangeSchoolRole, MembershipRoleAction, SchoolActor};
use axum::{
    extract::{Path, State},
    Json,
};
use domain::{school_membership::SchoolRole, user::Role};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeRoleRequest {
    role: String,
    action: String,
    reason: String,
}

/// 建校请求：school_id 是不可变租户键，name 只是展示名（可改）。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateSchoolRequest {
    school_id: String,
    name: String,
}

/// 入校成员请求：user_id 是已存在的全局平台账号。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddMemberRequest {
    user_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchoolCapabilityRequest {
    pub user_id: String,
    pub capability: String,
    pub grant: bool,
    pub reason: String,
}

/// 平台主管理员设置学校管理额外能力，当前仅支持 add_existing_account。
pub async fn set_school_capability(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(input): Json<SchoolCapabilityRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .school_memberships
        .set_school_capability(
            actor(&account),
            &school_id,
            &input.user_id,
            &input.capability,
            input.grant,
            &input.reason,
        )
        .await?;
    Ok(Json(
        json!({"ok": true, "school_id": school_id, "user_id": input.user_id, "capability": input.capability, "grant": input.grant}),
    ))
}

pub async fn list_school_capabilities(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let users = state
        .school_memberships
        .list_school_capabilities(actor(&account), &school_id)
        .await?;
    let can_add_existing = state
        .school_memberships
        .can_add_existing_account(actor(&account), &school_id)
        .await?;
    Ok(Json(
        json!({"ok": true, "school_id": school_id, "capability": "add_existing_account", "user_ids": users, "can_add_existing_account": can_add_existing}),
    ))
}

fn actor(account: &domain::user::TeacherAccount) -> SchoolActor<'_> {
    SchoolActor {
        user_id: &account.id,
        is_platform_admin: account.role == Role::Admin,
        is_teacher: account.role == Role::Teacher,
    }
}

/// GET /api/auth/schools：登录页公开的 active 学校目录。
pub async fn public_login_schools(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let schools = state.school_memberships.public_login_schools().await?;
    Ok(Json(json!({
        "ok": true,
        "schools": schools.iter().map(|school| json!({
            "school_id": school.id().as_str(),
            "name": school.name(),
            "active": school.is_active(),
        })).collect::<Vec<_>>()
    })))
}

/// 列出全部学校租户。仅平台主管理员可用。
pub async fn list_schools(
    State(state): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<Value>, ApiError> {
    let schools = state
        .school_memberships
        .list_schools(actor(&account))
        .await?;
    let items: Vec<Value> = schools
        .into_iter()
        .map(|s| {
            json!({
                "school_id": s.id().as_str(),
                "name": s.name(),
                "active": s.is_active()
            })
        })
        .collect();
    Ok(Json(json!({ "ok": true, "schools": items })))
}

/// 创建学校租户。仅平台主管理员可用；应用层再次校验 is_platform_admin。
pub async fn create_school(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Json(input): Json<CreateSchoolRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .school_memberships
        .create_school(actor(&account), &input.school_id, &input.name)
        .await?;
    Ok(Json(json!({"ok": true, "school_id": input.school_id})))
}

/// 把已有全局账号加入学校。仅平台主管理员或经特批 `add_existing_account` 的本校小管理员可用。
pub async fn add_member(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(input): Json<AddMemberRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .school_memberships
        .add_member(actor(&account), &school_id, &input.user_id)
        .await?;
    Ok(Json(json!({
        "ok": true,
        "school_id": school_id,
        "user_id": input.user_id
    })))
}

/// School roster. School admins see their own school only; role edits stay with
/// the platform master administrator.
pub async fn list_members(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    axum::extract::Query(query): axum::extract::Query<MemberQuery>,
) -> Result<Json<Value>, ApiError> {
    let page = state
        .school_memberships
        .list_members(
            actor(&account),
            &school_id,
            &query.keyword,
            query.limit,
            query.offset,
        )
        .await?;
    let members: Vec<Value> = page
        .members
        .into_iter()
        .map(|member| {
            json!({
                "user_id": member.user_id(),
                "active": member.is_active(),
                "roles": member.active_roles().iter().map(SchoolRole::as_key).collect::<Vec<_>>()
            })
        })
        .collect();
    Ok(Json(json!({
        "ok": true,
        "school_id": school_id,
        "total": page.total,
        "members": members
    })))
}

#[derive(Deserialize)]
pub struct MemberQuery {
    #[serde(default)]
    keyword: String,
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 {
    50
}

/// Read a member's roles. Platform admin: any school. School admin: own school only.
pub async fn member_roles(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, user_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let view = state
        .school_memberships
        .role_view(actor(&account), &school_id, &user_id)
        .await?;
    let roles: Vec<&str> = view
        .membership
        .active_roles()
        .iter()
        .map(SchoolRole::as_key)
        .collect();
    Ok(Json(json!({
        "ok": true,
        "school_id": school_id,
        "user_id": user_id,
        "active": view.membership.is_active(),
        "roles": roles
    })))
}

/// Change one ordinary role: platform administrator or this school's admin.
/// school_admin remains reserved for the application workflow; an actor can
/// never change its own roles or ordinary roles of another school admin.
pub async fn change_role(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, user_id)): Path<(String, String)>,
    Json(input): Json<ChangeRoleRequest>,
) -> Result<Json<Value>, ApiError> {
    let role = SchoolRole::parse(&input.role)?;
    let action = match input.action.as_str() {
        "grant" => MembershipRoleAction::Grant,
        "revoke" => MembershipRoleAction::Revoke,
        _ => {
            return Err(ApiError(domain::error::DomainError::invalid(
                "action 只能是 grant / revoke",
            )))
        }
    };
    state
        .school_memberships
        .change_role(
            actor(&account),
            ChangeSchoolRole {
                school_id,
                target_user_id: user_id,
                role,
                action,
                reason: input.reason,
            },
        )
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationRequest {
    reason: String,
}

/// Schools in which the authenticated teacher has an active teacher role.
pub async fn my_teacher_schools(
    State(state): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<Value>, ApiError> {
    let schools = state
        .school_memberships
        .teacher_schools(actor(&account))
        .await?;
    Ok(Json(
        json!({"ok": true, "schools": schools.into_iter().map(|s| json!({"school_id": s.id().as_str(), "name": s.name()})).collect::<Vec<_>>()}),
    ))
}

pub async fn my_school_admin_applications(
    State(state): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<Value>, ApiError> {
    let apps = state
        .school_memberships
        .my_school_admin_applications(actor(&account))
        .await?;
    Ok(Json(
        json!({"ok": true, "applications": apps.into_iter().map(|a| json!({
        "application_id": a.application_id, "school_id": a.school_id, "school_name": a.school_name,
        "status": a.status.as_key(), "reason": a.reason, "review_note": a.review_note,
        "created_at": a.created_at.format("%Y-%m-%d %H:%M:%S").to_string()
    })).collect::<Vec<_>>()}),
    ))
}

/// Teacher applies for school admin; pending requests are reviewed by the
/// platform master administrator.
pub async fn apply_school_admin(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(input): Json<ApplicationRequest>,
) -> Result<Json<Value>, ApiError> {
    let id = state
        .school_memberships
        .apply_school_admin(actor(&account), &school_id, &input.reason)
        .await?;
    Ok(Json(json!({"ok": true, "application_id": id})))
}

/// Platform master administrator lists applications by status.
pub async fn list_school_admin_applications(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    axum::extract::Query(query): axum::extract::Query<ApplicationQuery>,
) -> Result<Json<Value>, ApiError> {
    use domain::school_membership_port::SchoolAdminApplicationStatus;
    let status = match query.status.as_deref().unwrap_or("pending") {
        "pending" => SchoolAdminApplicationStatus::Pending,
        "approved" => SchoolAdminApplicationStatus::Approved,
        "rejected" => SchoolAdminApplicationStatus::Rejected,
        _ => return Err(ApiError(domain::error::DomainError::invalid("status 无效"))),
    };
    let list = state
        .school_memberships
        .list_school_admin_applications(actor(&account), status)
        .await?;
    Ok(Json(
        json!({"ok": true, "applications": list.into_iter().map(|a| json!({
        "application_id": a.application_id, "school_id": a.school_id, "user_id": a.user_id,
        "user_name": a.user_name, "school_name": a.school_name, "status": a.status.as_key(),
        "reason": a.reason, "review_note": a.review_note,
        "created_at": a.created_at.format("%Y-%m-%d %H:%M:%S").to_string()
    })).collect::<Vec<_>>()}),
    ))
}

#[derive(Deserialize)]
pub struct ApplicationQuery {
    status: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewApplicationRequest {
    approve: bool,
    #[serde(default)]
    note: String,
}

pub async fn review_school_admin_application(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(application_id): Path<i64>,
    Json(input): Json<ReviewApplicationRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .school_memberships
        .review_school_admin_application(
            actor(&account),
            application_id,
            input.approve,
            &input.note,
        )
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubjectApplicationRequest {
    subject: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchoolSubjectRequest {
    subject: String,
    qualified: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubjectReviewRequest {
    approve: bool,
    #[serde(default)]
    note: String,
}

fn application_json(a: domain::platform_capability::TeacherSubjectApplication) -> Value {
    json!({"application_id": a.application_id, "school_id": a.school_id, "school_name": a.school_name,
        "teacher_id": a.teacher_id, "subject": a.subject, "reason": a.reason, "status": a.status,
        "review_note": a.review_note, "created_at": a.created_at.format("%Y-%m-%d %H:%M:%S").to_string()})
}

pub async fn apply_subject(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(input): Json<SubjectApplicationRequest>,
) -> Result<Json<Value>, ApiError> {
    let id = state
        .platform_capabilities
        .submit_subject_application(&account, &school_id, &input.subject, &input.reason)
        .await?;
    Ok(Json(json!({"ok": true, "application_id": id})))
}

pub async fn my_admin_schools(
    State(state): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<Value>, ApiError> {
    let schools = state.school_access.admin_schools(&account).await?;
    Ok(Json(
        json!({"ok": true, "schools": schools.into_iter().map(|s| json!({"school_id": s.id().as_str(), "name": s.name(), "active": s.is_active()})).collect::<Vec<_>>()}),
    ))
}

pub async fn my_subjects(
    State(state): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<Value>, ApiError> {
    let applications = state
        .platform_capabilities
        .my_subject_applications(&account)
        .await?;
    let qualifications = state
        .platform_capabilities
        .list_teacher(account.id.as_str())
        .await?;
    Ok(Json(
        json!({"ok": true, "applications": applications.into_iter().map(application_json).collect::<Vec<_>>(), "subjects": qualifications["subjects"]}),
    ))
}

pub async fn school_subject_applications(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let list = state
        .platform_capabilities
        .school_subject_applications(&account, &school_id)
        .await?;
    Ok(Json(
        json!({"ok": true, "applications": list.into_iter().map(application_json).collect::<Vec<_>>()}),
    ))
}

pub async fn review_school_subject(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, application_id)): Path<(String, i64)>,
    Json(input): Json<SubjectReviewRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .platform_capabilities
        .review_subject_application(
            &account,
            &school_id,
            application_id,
            input.approve,
            &input.note,
        )
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn set_school_teacher_subject(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, teacher_id)): Path<(String, String)>,
    Json(input): Json<SchoolSubjectRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .platform_capabilities
        .set_school_subject(
            &account,
            &school_id,
            &teacher_id,
            &input.subject,
            input.qualified,
        )
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn get_school_teacher_subjects(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, teacher_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let subjects = state
        .platform_capabilities
        .list_school_subjects(&account, &school_id, &teacher_id)
        .await?;
    Ok(Json(json!({"ok": true, "subjects": subjects})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_parser_accepts_only_known_lowercase_keys() {
        assert_eq!(SchoolRole::parse("teacher").ok(), Some(SchoolRole::Teacher));
        assert_eq!(
            SchoolRole::parse("school_admin").ok(),
            Some(SchoolRole::SchoolAdmin)
        );
        for value in ["Teacher", "admin", "TEACHER", " student", ""] {
            assert!(SchoolRole::parse(value).is_err());
        }
    }
}
