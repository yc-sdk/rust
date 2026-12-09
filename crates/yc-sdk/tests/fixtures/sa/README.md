# Service account key fixtures (test-only keys, not used anywhere)

```sh
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out sa.key          # PKCS#8
openssl rsa -in sa.key -RSAPublicKey_out -outform DER -out sa-public.der
openssl rsa -in sa.key -traditional -out sa-pkcs1.pem                              # PKCS#1
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out ec-key.pem     # not RSA
```

`sa-key.json` is `{"id":"test-key-id","service_account_id":"test-sa-id","key_algorithm":"RSA_2048",
"private_key":"PLEASE DO NOT REMOVE THIS LINE! test fixture\n<contents of sa.key>"}`; `sa.key` is deleted.
