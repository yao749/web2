# 平台入口镜像：只做 Nginx 反代，不复制业务页面。
FROM nginx:1.27-alpine AS runtime
COPY deploy/nginx/web2.conf /etc/nginx/conf.d/default.conf
EXPOSE 80
