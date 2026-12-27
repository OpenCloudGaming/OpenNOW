# To be sourced. Makes a certificate for the stand-in seat, seat.pem and seat.key, from an authority of its own,
# authority.pem, in the current folder.
make_certificates() (
    # Git for Windows would take a subject for a path.
    export MSYS_NO_PATHCONV=1
    local new_key=(-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes)
    openssl req -x509 "${new_key[@]}" -days 30 -subj "/CN=Stand-in seat authority" -keyout authority.key -out authority.pem
    openssl req "${new_key[@]}" -subj "/CN=127.0.0.1" -keyout seat.key -out seat.csr
    echo "subjectAltName=IP:127.0.0.1" >seat.txt
    openssl x509 -req -in seat.csr -CA authority.pem -CAkey authority.key -CAcreateserial -days 30 -extfile seat.txt -out seat.pem
)
