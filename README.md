# unzip-ng

unzip-ng is a Rust unzip compatible with Debian's unzip, with compatibility
measured by differential tests against it.

## Development

Code can be written on any machine; building and testing happen on Linux. The
oracle is `/usr/bin/unzip`. CI uses the `debian:trixie` image with
`unzip 6.0-29+deb13u1`.

## License

MIT OR Apache-2.0.
