# vsftpd: LIST only. ProFTPD: MLSD and MFMT. Both require TLS session reuse on the data channel.
FROM debian:trixie-slim AS base
RUN apt-get update && apt-get install -y --no-install-recommends openssl \
 && useradd -m -s /bin/bash deck && echo 'deck:deck-test' | chpasswd \
 && openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj /CN=hostdeck-test \
      -keyout /etc/ssl/private/ftp.key -out /etc/ssl/private/ftp.crt

FROM base AS vsftpd
RUN apt-get install -y --no-install-recommends vsftpd && mkdir -p /var/run/vsftpd/empty
COPY vsftpd.sh /run.sh
CMD ["sh", "/run.sh"]

FROM base AS proftpd
RUN apt-get install -y --no-install-recommends proftpd-core proftpd-mod-crypto && mkdir -p /run/proftpd
COPY proftpd.conf /etc/proftpd-test.conf
CMD ["proftpd", "-n", "-c", "/etc/proftpd-test.conf"]
