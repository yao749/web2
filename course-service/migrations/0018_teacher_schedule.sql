-- 0018：教师课表（教师级，不挂在课程下）
-- 支持 Excel 解析出的节次和图片课表手动补的节次；同一教师只保留一份，重新上传覆盖。
create table if not exists teacher_schedule (
  teacher_id      varchar(32)  not null comment '教师工号',
  title           varchar(160) not null default '我的课表' comment '课表标题',
  source_kind     varchar(16)  not null default 'excel' comment 'excel/image/manual',
  original_name   varchar(160) not null default '' comment '原始文件名',
  stored_path     varchar(255) not null default '' comment '相对 UPLOAD_ROOT 的文件路径',
  size            bigint       not null default 0 comment '原文件字节数',
  entries_json    longtext     not null comment '解析/手动保存的节次 JSON',
  remind_minutes  int          not null default 15 comment '课前多少分钟提醒',
  created_at      datetime     not null default current_timestamp,
  updated_at      datetime     not null default current_timestamp on update current_timestamp,
  primary key (teacher_id)
) engine=InnoDB default charset=utf8mb4 collate=utf8mb4_0900_ai_ci comment='教师课表';
