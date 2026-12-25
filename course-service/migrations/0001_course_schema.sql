create table if not exists course (
  course_id       varchar(32)  not null comment '课程编号',
  teacher_id      varchar(32)  not null comment '开课教师工号',
  title           varchar(120) not null comment '课程标题',
  subtitle        varchar(160) not null default '' comment '副标题',
  description     varchar(1000) not null default '' comment '简介',
  interactive_url varchar(255) null comment '互动课堂地址，可空',
  visible         tinyint(1)   not null default 1 comment '学生是否可见',
  created_at      datetime     not null default current_timestamp,
  primary key (course_id),
  key idx_course_teacher (teacher_id)
) engine=InnoDB default charset=utf8mb4 collate=utf8mb4_0900_ai_ci comment='课程';

create table if not exists course_file (
  file_id       varchar(32)  not null comment '文件编号（uuid simple）',
  course_id     varchar(32)  not null comment '所属课程',
  original_name varchar(160) not null comment '原始文件名',
  stored_path   varchar(255) not null comment '相对存储路径（相对 UPLOAD_ROOT）',
  size          bigint       not null default 0 comment '字节数',
  kind          varchar(16)  not null default 'other' comment 'pdf/image/video/text/office/archive/other',
  visible       tinyint(1)   not null default 1 comment '学生是否可见',
  created_at    datetime     not null default current_timestamp,
  primary key (file_id),
  key idx_file_course (course_id)
) engine=InnoDB default charset=utf8mb4 collate=utf8mb4_0900_ai_ci comment='课程课件';
