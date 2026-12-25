-- 0002：课件制作 + 上课功能 + 存储治理（去重 / 压缩 / 教师课程目录）
-- 约定：文件实体仍然只存相对路径在 MySQL，真实字节落在 UPLOAD_ROOT 下
--        teachers/<教师工号>/courses/<课程编号>/ 目录里。

-- 1) 课件表补字段：内容指纹、压缩标记、压缩后大小
alter table course_file
  add column sha256      char(64) null comment '原始内容 SHA-256，用于同一课程内的去重' after kind,
  add column compressed  tinyint(1) not null default 0 comment '磁盘上是否是 gzip 压缩存储' after sha256,
  add column stored_size bigint null comment '磁盘实际占用字节数（压缩后）' after compressed;

-- 2) 课时（一节课 = 一个课时，课件挂在课时上）
create table if not exists course_lesson (
  lesson_id   varchar(32)  not null comment '课时编号',
  course_id   varchar(32)  not null comment '所属课程',
  title       varchar(120) not null comment '课时标题',
  summary     varchar(500) not null default '' comment '这节课要讲什么',
  sort_no     int          not null default 0 comment '排序（升序）',
  visible     tinyint(1)   not null default 1 comment '学生是否可见',
  created_at  datetime     not null default current_timestamp,
  primary key (lesson_id),
  key idx_lesson_course (course_id, sort_no)
) engine=InnoDB default charset=utf8mb4 collate=utf8mb4_0900_ai_ci comment='课时';

-- 3) 课件条目：既可以是平台上现做的页面型课件（kind=page），也可以是上传的文件（kind=file）
create table if not exists course_material (
  material_id varchar(32)   not null comment '课件条目编号',
  course_id   varchar(32)   not null comment '所属课程',
  lesson_id   varchar(32)   null comment '所属课时，可空（放课程资料区）',
  title       varchar(160)  not null comment '课件标题',
  kind        varchar(8)    not null default 'page' comment 'page=平台内制作，file=上传文件',
  content     mediumtext    null comment '页面型课件内容（HTML）',
  file_id     varchar(32)   null comment 'kind=file 时关联 course_file.file_id',
  sort_no     int           not null default 0 comment '同一课时内排序',
  visible     tinyint(1)    not null default 1 comment '学生是否可见',
  created_at  datetime      not null default current_timestamp,
  updated_at  datetime      not null default current_timestamp on update current_timestamp,
  primary key (material_id),
  key idx_material_course (course_id, lesson_id, sort_no),
  key idx_material_file (file_id)
) engine=InnoDB default charset=utf8mb4 collate=utf8mb4_0900_ai_ci comment='课件（页面型/文件型）';

-- 4) 上课会话：教师点“上课”后产生，学生端跟着当前课件走
create table if not exists class_session (
  session_id  varchar(32) not null comment '会话编号',
  course_id   varchar(32) not null comment '课程',
  lesson_id   varchar(32) null comment '本次上的是哪个课时',
  material_id varchar(32) null comment '当前翻到的课件条目',
  teacher_id  varchar(32) not null comment '发起教师',
  status      varchar(8)  not null default 'LIVE' comment 'LIVE/ENDED',
  started_at  datetime    not null default current_timestamp,
  ended_at    datetime    null,
  primary key (session_id),
  key idx_session_course (course_id, status),
  key idx_session_teacher (teacher_id, status)
) engine=InnoDB default charset=utf8mb4 collate=utf8mb4_0900_ai_ci comment='上课会话';
