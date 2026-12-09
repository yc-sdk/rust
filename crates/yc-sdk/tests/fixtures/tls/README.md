# TLS test fixtures

Test-only keys, valid for 100 years. Never use them for anything else. Regenerate with:

```sh
openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 36500 \
  -subj "/CN=yc-sdk test CA" -addext "basicConstraints=critical,CA:TRUE"

openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr -subj "/CN=localhost"
printf "subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n" > ext.cnf
openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -out server.pem \
  -days 36500 -extfile ext.cnf

openssl req -newkey rsa:2048 -nodes -keyout client.key -out client.csr -subj "/CN=yc-sdk test client"
printf "extendedKeyUsage=clientAuth\n" > ext.cnf
openssl x509 -req -in client.csr -CA ca.pem -CAkey ca.key -CAcreateserial -out client.pem \
  -days 36500 -extfile ext.cnf

rm -f *.csr *.srl ext.cnf
```
