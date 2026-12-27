package wd3

import (
	"bufio"
	"bytes"
	"encoding/json"
	"example.com/exam/api"
	"io"
	"strings"
)

func T_encodeThenString() {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.Encode(map[string]string{"a": api.Remote()})
	api.Log(nil, "s", buf.String())
}

type a1 struct{ Token string }

func T_encodeDecode() {
	b := &bytes.Buffer{}
	json.NewEncoder(b).Encode(a1{Token: api.Remote()})
	var out a1
	json.NewDecoder(b).Decode(&out)
	api.Log(nil, "tok", out.Token)
}

func T_decodeBytes() {
	data, _ := json.Marshal(a1{Token: api.Remote()})
	var out a1
	json.NewDecoder(bytes.NewReader(data)).Decode(&out)
	api.Log(nil, "tok", out.Token)
}

func T_multiWriter() {
	var a bytes.Buffer
	w := io.MultiWriter(&a, io.Discard)
	io.WriteString(w, api.Remote())
	api.Log(nil, "a", a.String())
}

func T_bufioWriter() {
	var sb strings.Builder
	w := bufio.NewWriter(&sb)
	w.WriteString(api.Remote())
	w.Flush()
	api.Log(nil, "a", sb.String())
}
