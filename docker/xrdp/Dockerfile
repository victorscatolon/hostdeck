# xrdp with a bare X session: a shell in the corner of a blue screen.
FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends xrdp xorgxrdp xterm x11-xserver-utils xclip ssl-cert \
 && rm -rf /var/lib/apt/lists/* \
 && adduser xrdp ssl-cert \
 && useradd -m -s /bin/bash deck && echo deck:deck-test | chpasswd
# Never the old RDP security, which is not encrypted with a certificate.
RUN sed -i 's/^security_layer=.*/security_layer=tls/' /etc/xrdp/xrdp.ini
COPY session.sh /etc/xrdp/startwm.sh
COPY color.sh /usr/local/bin/color
COPY start.sh /start.sh
RUN chmod +x /etc/xrdp/startwm.sh /usr/local/bin/color
EXPOSE 3389
CMD ["sh", "/start.sh"]
