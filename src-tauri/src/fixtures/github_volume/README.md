# Loopback GitHub TLS fixture

`cert.pem` and `key.pem` are test-only TLS material for the loopback
`api.github.com` receiver in `github_partial_tests.rs`. The private key is public
fixture data, not a GitHub credential.

The certificate was generated with:

```sh
openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout key.pem -out cert.pem -subj /CN=api.github.com \
  -addext subjectAltName=DNS:api.github.com \
  -addext basicConstraints=critical,CA:FALSE -days 3650
```
