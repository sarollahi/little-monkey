#!/bin/sh
# Stands in for `ssh` in tests. It drops the options and the host, then runs the
# rest in another home, as a login over SSH would. On the host `bare` the program
# is not installed, and the host `away` cannot be reached.
echo "$@" >> "$LM_TEST_SSH_LOG"
while :; do
  case "$1" in
    -T|-t) shift ;;
    -*) shift 2 ;;
    *) break ;;
  esac
done
host="$1"
shift
if [ "$host" = away ]; then
  echo "ssh: connect to host away: Connection refused" >&2
  exit 255
fi
path="$LM_TEST_THERE/bin:/usr/bin:/bin"
[ "$host" = bare ] && path=/usr/bin:/bin
echo "Welcome to $host"
cd "$LM_TEST_THERE/home" || exit 1
# Not `exec`: ending this program only closes the connection.
HOME="$LM_TEST_THERE/home" XDG_DATA_HOME="$LM_TEST_THERE/data" PATH="$path" sh -c "$*"
exit $?
