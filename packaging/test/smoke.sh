#!/bin/bash
# Installs Stithy from /dist the way a distribution would and checks the
# daemon starts. Used by CI in a container per distribution (the repository at /src, read-only).
#   KIND=rpm|deb|arch|script   how it is installed
set -eu
KIND=${KIND:-rpm}
PKG=stithy
quiet() { "$@" >/tmp/install.log 2>&1 || { tail -20 /tmp/install.log; exit 1; }; }

case "$KIND" in
  rpm)
    # Red Hat's UBI has neither tmux nor bubblewrap (full RHEL 9 has them in BaseOS).
    for p in tmux bubblewrap; do
      if ! dnf list -q $p >/dev/null 2>&1; then
        quiet dnf install -y --repofrompath=c9s,https://mirror.stream.centos.org/9-stream/BaseOS/$(uname -m)/os/ --setopt=c9s.gpgcheck=0 $p
      fi
    done
    quiet dnf install -y /dist/$PKG-0.1.0-1.x86_64.rpm
    # Fedora's container image comes without runuser, which the checks below use.
    command -v runuser >/dev/null || quiet dnf install -y /usr/sbin/runuser
    rpm -q $PKG tmux git bubblewrap ;;
  deb)
    export DEBIAN_FRONTEND=noninteractive
    quiet apt-get update
    quiet apt-get install -y curl /dist/${PKG}_0.1.0-1_amd64.deb
    dpkg -s $PKG tmux git bubblewrap | grep -E '^(Package|Status)' ;;
  arch)
    # makepkg runs as a user, with the release's files already in place.
    quiet pacman -Syu --noconfirm --needed base-devel tmux git bubblewrap curl
    useradd -m builder
    b=/home/builder/pkg && mkdir -p $b
    cp /src/packaging/arch/PKGBUILD /src/packaging/arch/stithy.install $b/
    # Every source the PKGBUILD names, by the name it gives it, and the tarball as a release has it.
    cp /src/packaging/systemd/stithy.service $b/stithy.service
    cp /src/packaging/systemd/stithy-runner.service $b/stithy-runner.service
    cp /src/packaging/systemd/user/stithy-runner.service $b/stithy-runner.user.service
    cp /src/packaging/sysusers.conf $b/stithy.sysusers
    cp /src/packaging/config.toml $b/config.toml
    tar -czf $b/stithyd-0.1.0-x86_64-linux.tar.gz -C /dist stithyd catalog -C /src LICENSE LICENSE-MIT NOTICE THIRD-PARTY-LICENSES
    chown -R builder $b
    quiet runuser -u builder -- sh -c "cd $b && makepkg -f --noconfirm"
    quiet pacman -U --noconfirm $b/stithy-bin-0.1.0-1-x86_64.pkg.tar.zst
    pacman -Q stithy-bin ;;
  script)
    # On Ubuntu, with what the script expects to find.
    export DEBIAN_FRONTEND=noninteractive
    quiet apt-get update
    quiet apt-get install -y systemd tmux git bubblewrap curl
    quiet sh /src/packaging/install.sh --binary /dist/stithyd ;;
  *) echo "unknown KIND $KIND" >&2; exit 1 ;;
esac

id stithy
stat -c '%U:%G %a %n' /etc/stithy/config.toml /var/lib/stithy
echo "correct horse battery" | runuser -u stithy -- stithyd user add admin --admin
runuser -u stithy -- env HOME=/var/lib/stithy stithyd serve >/tmp/log 2>&1 &
for _ in $(seq 20); do curl -sf -o /dev/null http://127.0.0.1:7420/api/health && break; sleep 0.5; done
curl -sf http://127.0.0.1:7420/api/health; echo
curl -sf -o /dev/null -w "ui %{http_code}\n" http://127.0.0.1:7420/
# The default set came from the catalog installed beside the binary.
test -f /usr/share/stithy/catalog/index.json || { echo "no catalog in /usr/share/stithy/catalog"; ls -la /usr/share/stithy /usr/share/stithy/catalog 2>&1 | head; exit 1; }
# The session cookie is Secure: curl before 7.79 (RHEL 9's) keeps none from plain http, so it is passed by hand.
cookie=$(curl -sf -D - -o /dev/null -H 'content-type: application/json' -d '{"username":"admin","password":"correct horse battery"}' http://127.0.0.1:7420/api/auth/login | sed -n 's/^set-cookie: *\([^;]*\).*/\1/Ip' | head -1)
curl -sf -H "cookie: $cookie" http://127.0.0.1:7420/api/plugins | grep -q '"id":"knowledge"' || { echo "the default set wasn't installed"; tail -30 /tmp/log; exit 1; }
echo "the default set is installed from the catalog"
echo "$KIND: installed, and it serves"
