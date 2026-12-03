#!/bin/sh
# Builds the downloads into dist/. Run on a Mac with Xcode, Rust, Node and Docker.
#
#   install/build.sh [macos] [linux]
set -eu
cd "$(dirname "$0")/.."
mkdir -p dist

# pack NAME PROGRAM [POSTGRES_FOLDER]
pack() {
    folder=dist/meterhouse-$1
    rm -rf "$folder"
    mkdir "$folder"
    cp "$2" install/install.sh install/meterhouse.toml LICENSE README.md PLAN.md CHANGELOG.md dist/THIRD-PARTY.txt "$folder/"
    [ -z "${3:-}" ] || cp -R "$3" "$folder/postgres"
    flags=
    [ "$(uname -s)" != Darwin ] || flags="--no-xattrs --no-mac-metadata"
    # shellcheck disable=SC2086
    tar $flags -C dist -czf "$folder.tar.gz" "$(basename "$folder")"
    rm -rf "$folder"
    ls -lh "$folder.tar.gz"
}

# PostgreSQL from the official source, trimmed to what Meterhouse needs and movable to any folder.
PG=18.7
PG_SHA256=441dfae4280cae3e0425e5f876f80559fb0731c140f1aae22b3e5a54d0411bfd

postgres() {
    out=$PWD/dist/cache/postgres-$PG-$1
    [ ! -d "$out" ] || return 0
    mkdir -p dist/cache
    source=dist/cache/postgresql-$PG.tar.bz2
    [ -f $source ] || curl -fsSL -o $source https://ftp.postgresql.org/pub/source/v$PG/postgresql-$PG.tar.bz2
    echo "$PG_SHA256  $source" | shasum -a 256 -c - >/dev/null
    work=$(mktemp -d)
    tar -C "$work" -xjf $source
    (
        cd "$work/postgresql-$PG"
        export MACOSX_DEPLOYMENT_TARGET=13.0
        arch "-$1" ./configure --prefix=/meterhouse-pg --without-icu --without-readline --without-zlib >/dev/null
        # Apple's linker sometimes crashes. The second try only builds what is missing.
        arch "-$1" make -s -j8 >/dev/null || arch "-$1" make -s >/dev/null
        arch "-$1" make -s install DESTDIR="$work/out" >/dev/null
    )
    made=$work/out/meterhouse-pg
    mkdir -p "$out.new/bin"
    for program in postgres initdb psql pg_dump; do cp "$made/bin/$program" "$out.new/bin/"; done
    cp -R "$made/share" "$made/lib" "$out.new/"
    # Not needed to run: documentation, files for compiling extensions, and replication.
    rm -rf "$out.new"/share/doc "$out.new"/share/man "$out.new"/lib/pkgconfig "$out.new"/lib/*.a
    rm -rf "$out.new"/lib/postgresql/pgxs "$out.new"/lib/postgresql/libpqwalreceiver.*
    for program in "$out.new"/bin/*; do
        install_name_tool -change /meterhouse-pg/lib/libpq.5.dylib @executable_path/../lib/libpq.5.dylib "$program"
        codesign -f -s - "$program"
    done
    cp "$work/postgresql-$PG/COPYRIGHT" "$out.new/COPYRIGHT"
    rm -rf "$work"
    mv "$out.new" "$out"
}

macos() {
    for arch in arm64 x86_64; do
        rust=$(echo $arch | sed s/arm64/aarch64/)-apple-darwin
        rustup target add "$rust"
        MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --release --target "$rust"
        postgres $arch
        pack "macos-$arch" "target/$rust/release/meterhouse" "dist/cache/postgres-$PG-$arch"
    done
}

linux() {
    docker run --rm -v "$PWD:/src:ro" -v "$PWD/dist:/out" -v meterhouse-build:/build -w /src \
        -e CARGO_TARGET_DIR=/build/target -e CARGO_HOME=/build/cargo -e HOST_OWNER="$(id -u):$(id -g)" \
        rust:1.86-bookworm sh -euc '
            case $(uname -m) in
                aarch64) other=x86_64 package=gcc-x86-64-linux-gnu ;;
                *) other=aarch64 package=gcc-aarch64-linux-gnu ;;
            esac
            apt-get update -qq && apt-get install -y -qq $package >/dev/null
            rustup target add $other-unknown-linux-gnu
            export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc
            export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
            mkdir -p /out/cache
            for a in aarch64 x86_64; do
                cargo build --release --locked --target $a-unknown-linux-gnu
                install -D -m 755 /build/target/$a-unknown-linux-gnu/release/meterhouse /out/cache/linux-$a/meterhouse
            done
            chown -R $HOST_OWNER /out/cache/linux-*'
    for arch in aarch64 x86_64; do pack "ubuntu-$arch" dist/cache/linux-$arch/meterhouse; done
}

(cd web && npm ci --no-audit --no-fund && npm run build)
cp install/install.sh dist/
install/licences.sh > dist/THIRD-PARTY.txt
for target in ${*:-macos linux}; do $target; done
