common="background=NO
listen=YES
listen_ipv6=NO
anonymous_enable=NO
local_enable=YES
write_enable=YES
local_umask=022
seccomp_sandbox=NO
pasv_enable=YES
max_per_ip=0
xferlog_enable=NO
ssl_enable=YES
allow_anon_ssl=NO
rsa_cert_file=/etc/ssl/private/ftp.crt
rsa_private_key_file=/etc/ssl/private/ftp.key
require_ssl_reuse=YES
ssl_ciphers=HIGH
force_local_logins_ssl=NO
force_local_data_ssl=NO"
printf '%s\nlisten_port=42121\npasv_min_port=42130\npasv_max_port=42149\n' "$common" > /etc/vsftpd-explicit.conf
printf '%s\nlisten_port=42990\nimplicit_ssl=YES\npasv_min_port=42150\npasv_max_port=42169\n' "$common" > /etc/vsftpd-implicit.conf
vsftpd /etc/vsftpd-explicit.conf &
vsftpd /etc/vsftpd-implicit.conf &
wait
