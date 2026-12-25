# A bare X server with a shell in the corner of a blue screen.
FROM alpine:3.25
RUN apk add --no-cache tigervnc xterm xsetroot font-misc-misc \
 && adduser -D -s /bin/sh deck
COPY start.sh /start.sh
USER deck
CMD ["sh", "/start.sh"]
