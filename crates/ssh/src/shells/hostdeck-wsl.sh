# Runs inside WSL and becomes the login shell of the distribution.
case $SHELL in
  */bash) HOSTDECK_LOGIN=1 exec "$SHELL" --init-file "$HOSTDECK_SHELL/hostdeck.bash" -i ;;
  */zsh)
    HOSTDECK_ZDOTDIR=$ZDOTDIR ZDOTDIR=$HOSTDECK_SHELL/zsh
    export HOSTDECK_ZDOTDIR ZDOTDIR
    exec "$SHELL" -l -i
    ;;
  *)
    unset HOSTDECK_MARK
    exec "${SHELL:-/bin/sh}" -l
    ;;
esac
