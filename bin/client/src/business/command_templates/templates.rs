use super::Snippet;

pub(super) fn seed() -> Vec<Snippet> {
    [
        (
            0,
            "系统概况",
            "hostname; uptime; free -h; df -h",
            "Linux：主机名、运行时间、内存与磁盘。一次查看，只读。",
        ),
        (
            0,
            "CPU 占用最高的进程",
            "ps -eo pid,user,pcpu,pmem,comm --sort=-pcpu | head -n 15",
            "查看 CPU 使用率最高的进程。",
        ),
        (0, "内存与交换区", "free -h", "查看内存与交换区的用量。"),
        (
            0,
            "磁盘容量与 inode",
            "df -h; df -i",
            "查看文件系统容量与 inode。",
        ),
        (
            0,
            "目录空间占用",
            "du -h --max-depth=1 -- {{path}} | sort -h",
            "按占用查看目录下的一级项目。",
        ),
        (
            1,
            "异常服务",
            "systemctl --failed --no-pager",
            "查看启动失败的服务。",
        ),
        (
            1,
            "查询服务状态",
            "systemctl status --no-pager -- {{service}}",
            "查看指定服务的状态。",
        ),
        (
            1,
            "重启服务并检查",
            "sudo systemctl restart {{service}} && systemctl status --no-pager {{service}}",
            "重启指定服务并查看状态。",
        ),
        (
            1,
            "重新加载服务配置",
            "sudo systemctl reload {{service}}",
            "重新加载服务配置。",
        ),
        (
            1,
            "重启整台主机",
            "sudo systemctl reboot",
            "会中断主机上的会话和服务，执行前请确认目标。",
        ),
        (
            1,
            "检查 Nginx 配置",
            "sudo nginx -t",
            "检查 Nginx 配置语法。",
        ),
        (
            1,
            "检查并重新加载 Nginx",
            "sudo nginx -t && sudo systemctl reload nginx",
            "配置检查通过后才重新加载。",
        ),
        (
            2,
            "服务最近日志",
            "journalctl --no-pager -n 100 -u {{service}}",
            "查看服务最近的 100 行日志。",
        ),
        (
            2,
            "文件最近日志",
            "tail -n 100 -- {{path}}",
            "查看日志文件末尾。",
        ),
        (
            2,
            "本次启动警告",
            "journalctl -b -p warning --no-pager",
            "查看本次启动以来的警告和错误。",
        ),
        (
            3,
            "网卡与 IP 地址",
            "ip -br address",
            "查看本机网络接口及地址。",
        ),
        (3, "路由表", "ip route", "查看当前路由表。"),
        (3, "监听端口", "ss -lntup", "查看本机监听端口。"),
        (
            3,
            "DNS 解析",
            "getent ahosts {{host}}",
            "按系统配置解析指定域名。",
        ),
        (4, "容器列表", "docker ps -a", "查看所有 Docker 容器。"),
        (
            4,
            "容器最近日志",
            "docker logs --tail 100 -- {{container}}",
            "查看指定容器的日志。",
        ),
        (
            4,
            "容器资源占用",
            "docker stats --no-stream",
            "查看一次容器资源采样。",
        ),
        (4, "本地镜像", "docker image ls", "查看本地镜像。"),
        (
            4,
            "容器磁盘用量",
            "docker system df",
            "查看 Docker 磁盘用量。",
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (category, name, command, description))| Snippet {
        id,
        category,
        name: name.into(),
        command: command.into(),
        description: description.into(),
        builtin: true,
        favorite: false,
    })
    .collect()
}
