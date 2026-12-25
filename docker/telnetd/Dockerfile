FROM alpine:3.25
RUN apk add --no-cache busybox-extras && adduser -D deck && echo 'deck:deck-test' | chpasswd
CMD ["telnetd", "-F", "-l", "/bin/login"]
