# Universal FFI — przykład

cc -shared -fPIC witaj.c -o libwitaj.so
rdza ffi info witaj.rdza
rdza ffi call witaj.rdza dodaj 20 22
rdza ffi call witaj.rdza powitaj Armani
rdza ffi gen witaj.rdza --lang python
