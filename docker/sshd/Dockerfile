FROM alpine:3.25
RUN apk add --no-cache openssh-server openssh-sftp-server openssh-server-pam bash mysql-client mariadb-connector-c postgresql17-client \
    xauth xdpyinfo xeyes \
 && ssh-keygen -A && adduser -D -s /bin/bash deck && echo 'deck:deck-test' | chpasswd \
 && mkdir -p /home/deck/.ssh && chmod 700 /home/deck/.ssh
COPY id_test.pub /home/deck/.ssh/authorized_keys
RUN chown -R deck:deck /home/deck/.ssh && chmod 600 /home/deck/.ssh/authorized_keys \
 && printf '%s\n' 'Port 22' 'PasswordAuthentication yes' 'KbdInteractiveAuthentication yes' 'UsePAM yes' \
    'AllowTcpForwarding yes' 'GatewayPorts clientspecified' 'MaxSessions 50' 'MaxStartups 100:30:200' \
    'X11Forwarding yes' 'XAuthLocation /usr/bin/xauth' \
    'Subsystem sftp /usr/lib/ssh/sftp-server' > /etc/ssh/sshd_config
CMD ["/usr/sbin/sshd.pam", "-D", "-e"]
