#![forbid(unsafe_code)]
//! 领域层：实体、值对象、领域错误、仓储端口（trait）。
//! 这一层不依赖数据库、框架、HTTP，只表达“业务上成立的东西”。

pub mod account_closure;
pub mod account_closure_port;
pub mod ai;
pub mod certificate;
pub mod class;
pub mod course;
pub mod deck;
pub mod discussion;
pub mod error;
pub mod exam;
pub mod file;
pub mod gomoku;
pub mod grade;
pub mod intern_request;
pub mod intern_request_port;
pub mod lesson;
pub mod login_ip_whitelist_port;
pub mod net_guard;
pub mod network;
pub mod oj_mapping;
pub mod oj_mapping_port;
pub mod platform_capability;
pub mod platform_capability_port;
pub mod ports;
pub mod pptx;
pub mod programming;
pub mod repository;
pub mod schedule;
pub mod school;
pub mod school_membership;
pub mod school_membership_port;
pub mod session;
pub mod student;
pub mod suggestion;
pub mod theme;
pub mod transfer;
pub mod user;
pub mod wrong_question;

pub use error::DomainError;
