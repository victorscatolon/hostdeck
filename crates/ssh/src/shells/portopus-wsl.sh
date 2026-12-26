# Runs inside WSL and becomes the login shell of the distribution.
case $SHELL in
  */bash) PORTOPUS_LOGIN=1 exec "$SHELL" --init-file "$PORTOPUS_SHELL/portopus.bash" -i ;;
  */zsh)
    PORTOPUS_ZDOTDIR=$ZDOTDIR ZDOTDIR=$PORTOPUS_SHELL/zsh
    export PORTOPUS_ZDOTDIR ZDOTDIR
    exec "$SHELL" -l -i
    ;;
  *)
    unset PORTOPUS_MARK
    exec "${SHELL:-/bin/sh}" -l
    ;;
esac
