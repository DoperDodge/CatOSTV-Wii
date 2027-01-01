# CatosTV: runs inside Android, as its user "shell", for as long as a Wii hand
# is used there (/usr/local/lib/catostv/android-hand starts it).
#
# Android TV's own keyboard knows the D-pad only and lies over the text box all
# the same, so it is switched off meanwhile and CatosTV's keyboard opens
# instead. Afterwards it is as it was before. Should this end without getting
# that far, the next time does it (and Android itself switches its keyboard on
# when it starts without one).
TMP=/data/local/tmp
KEYBOARDS=$TMP/catostv-keyboards

# Is Android's own system there to be asked?
answers() { ime list -s >/dev/null 2>&1; }
answers || { echo "Android is still starting" >&2; exit 1; }

# One at a time: the one before may still be switching it on again. (Android's
# shell keeps such a file to itself unless a command is given it.)
exec 9>$TMP/catostv-hand.lock
flock 9 9>&9

# What is switched on, and then the one that is used.
[ -s $KEYBOARDS ] || {
  ime list -s
  settings get secure default_input_method
} >$KEYBOARDS
# The helper does this once more whenever Android switches one on again.
OFF='for keyboard in $(ime list -s); do ime disable "$keyboard"; done >/dev/null'
eval "$OFF"

CLASSPATH=$TMP/catostv-hand.jar app_process /system/bin catostv.Hand "$OFF"

used=null
while read -r keyboard; do
  used=$keyboard
  [ "$keyboard" = null ] || ime enable "$keyboard" >/dev/null
done <$KEYBOARDS
[ "$used" = null ] || ime set "$used" >/dev/null
# (Not if that ended, and this with it: then the next time does it.)
if answers; then rm -f $KEYBOARDS; fi
