# Source from a build script under set -e. On Mac, exclude the cleaner
# and other writers of this package until the finished files are ready.
hold_package() {
  [ "$(uname)" = Darwin ] || return 0
  mkdir -p "$1/.blood"
  exec 5<"$1/.blood" 6<"$2"
  /usr/bin/perl -MFcntl=:flock -e 'open(my $store, "<&=5") or die $!; flock($store, LOCK_SH) or die $!;
    open(my $package, "<&=6") or die $!; flock($package, LOCK_EX) or die $!'
}
