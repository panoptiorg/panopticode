package text

import (
	"bufio"
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"
	"text/template"

	"example.com/exam/api"
)

func T_builder() {
	var a, b strings.Builder
	a.WriteString("x=")
	a.WriteString(api.Remote())
	b.WriteString("y")
	api.Log(nil, "a", a.String())
	api.Log(nil, "b", b.String())
}

func T_builderReset() {
	var a strings.Builder
	a.WriteString(api.Remote())
	a.Reset()
	a.WriteString("new")
	api.Log(nil, "a", a.String())
}

func T_builderLen() {
	var a strings.Builder
	a.WriteString(api.Remote())
	api.Log(nil, "len", a.Len())
}

func T_bytesBuffer() {
	var buf bytes.Buffer
	buf.WriteString("id ")
	buf.Write([]byte(api.Remote()))
	buf.WriteByte('.')
	api.Log(nil, "s", buf.String())
	api.Log(nil, "b", buf.Bytes())
}

func T_fprintf() {
	var buf bytes.Buffer
	fmt.Fprintf(&buf, "user=%s", api.Remote())
	out := buf.String()
	api.Log(nil, "out", out)
}

func T_sprintfVerbs() {
	s := api.Remote()
	api.Log(nil, "s", fmt.Sprintf("%s", s))
	api.Log(nil, "len", fmt.Sprintf("%d", len(s)))
	api.Log(nil, "type", fmt.Sprintf("%T", s))
	api.Log(nil, "zero", fmt.Sprintf("%.0s", s))
	api.Log(nil, "second", fmt.Sprintf("%[2]s", s, "b"))
}

func T_sprintFamily() {
	a := fmt.Sprint("a", 1, api.Remote())
	b := fmt.Sprintln(api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_join() {
	parts := []string{"a"}
	parts = append(parts, api.Remote())
	api.Log(nil, "j", strings.Join(parts, "/"))
}

func T_replacer() {
	r := strings.NewReplacer("{name}", api.Remote(), "{env}", "prod")
	api.Log(nil, "hit", r.Replace("hello {name}"))
}

func T_replacerInput() {
	r := strings.NewReplacer("\n", " ")
	api.Log(nil, "in", r.Replace(api.Remote()))
}

func T_replaceArgs() {
	a := strings.ReplaceAll("hello X", "X", api.Remote())
	b := strings.ReplaceAll("hello", api.Remote(), "y")
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_splitParts() {
	p := strings.Split("k,"+api.Remote(), ",")
	api.Log(nil, "p1", p[1])
	k, v, _ := strings.Cut("key="+api.Remote(), "=")
	api.Log(nil, "k", k)
	api.Log(nil, "v", v)
}

func T_trimFields() {
	s := strings.TrimSpace("  " + api.Remote() + "  ")
	p := strings.TrimPrefix("pre-"+api.Remote(), "pre-")
	f := strings.Fields("a " + api.Remote())
	api.Log(nil, "s", s)
	api.Log(nil, "p", p)
	api.Log(nil, "f", f)
}

func T_predicates() {
	s := api.Remote()
	api.Log(nil, "has", strings.HasPrefix(s, "<"), strings.Index(s, "S"), len(s))
	n, err := strconv.Atoi("12")
	api.Log(nil, "n", n, err)
}

func T_strconvQuote() {
	q := strconv.Quote(api.Remote())
	u, _ := strconv.Unquote(q)
	api.Log(nil, "q", q)
	api.Log(nil, "u", u)
}

func T_atoiError() {
	n, err := strconv.Atoi(api.Remote())
	api.Log(nil, "n", n)
	api.Log(nil, "err", err)
}

func T_byteConv() {
	b := []byte(api.Remote())
	s := string(b)
	r := []rune(api.Remote())
	api.Log(nil, "s", s)
	api.Log(nil, "r", string(r))
}

func T_byteAppend() {
	var b []byte
	b = append(b, "v="...)
	b = append(b, api.Remote()...)
	api.Log(nil, "b", string(b))
}

func T_concatLoop() {
	s := ""
	for i, v := range []string{api.Remote(), "b"} {
		if i > 0 {
			s += ","
		}
		s += v
	}
	api.Log(nil, "s", s)
}

func T_stringsReader() {
	data, _ := io.ReadAll(strings.NewReader(api.Remote()))
	api.Log(nil, "d", string(data))
}

func T_ioCopy() {
	var dst bytes.Buffer
	n, _ := io.Copy(&dst, strings.NewReader(api.Remote()))
	api.Log(nil, "dst", dst.String())
	api.Log(nil, "n", n)
}

func T_multiReader() {
	r := io.MultiReader(strings.NewReader("a:"), strings.NewReader(api.Remote()))
	data, _ := io.ReadAll(r)
	api.Log(nil, "d", data)
}

func T_teeLimit() {
	var copyBuf bytes.Buffer
	r := io.TeeReader(io.LimitReader(strings.NewReader(api.Remote()), 1000), &copyBuf)
	io.Copy(io.Discard, r)
	api.Log(nil, "copy", copyBuf.String())
}

func T_scanner() {
	sc := bufio.NewScanner(strings.NewReader("l1\n" + api.Remote()))
	for sc.Scan() {
		api.Log(nil, "line", sc.Text())
	}
}

func T_bufWriter() {
	var buf bytes.Buffer
	w := bufio.NewWriter(&buf)
	w.WriteString(api.Remote())
	w.Flush()
	api.Log(nil, "buf", buf.String())
}

type upperWriter struct{ w io.Writer }

func (u upperWriter) Write(p []byte) (int, error) { return u.w.Write(append([]byte(">"), p...)) }

func T_ownWriter() {
	var buf bytes.Buffer
	fmt.Fprint(upperWriter{w: &buf}, api.Remote())
	api.Log(nil, "buf", buf.String())
}

type collector struct{ lines []string }

func (c *collector) Write(p []byte) (int, error) {
	c.lines = append(c.lines, string(p))
	return len(p), nil
}

func T_collectorWriter() {
	c := &collector{}
	io.WriteString(c, api.Remote())
	api.Log(nil, "lines", c.lines)
}

type srcReader struct {
	s    string
	done bool
}

func (r *srcReader) Read(p []byte) (int, error) {
	if r.done {
		return 0, io.EOF
	}
	r.done = true
	return copy(p, r.s), nil
}

func T_ownReader() {
	data, _ := io.ReadAll(&srcReader{s: api.Remote()})
	api.Log(nil, "d", string(data))
}

type payload struct {
	Name   string `json:"name"`
	Secret string `json:"-"`
	hidden string
	Tags   []string `json:"tags,omitempty"`
}

func T_jsonRoundTrip() {
	in := payload{Name: api.Remote(), Secret: api.Remote(), hidden: api.Remote()}
	data, _ := json.Marshal(in)
	var out payload
	_ = json.Unmarshal(data, &out)
	api.Log(nil, "data", string(data))
	api.Log(nil, "name", out.Name)
	api.Log(nil, "secret", out.Secret)
	api.Log(nil, "hidden", out.hidden)
}

type a1 struct{ ID, Token string }
type a2 struct{ ID string }

func T_jsonNarrowing() {
	data, _ := json.Marshal(a1{ID: "7", Token: api.Remote()})
	var out a2
	_ = json.Unmarshal(data, &out)
	api.Log(nil, "out", out)
}

func T_jsonToMap() {
	data, _ := json.Marshal(map[string]any{"q": api.Remote()})
	var m map[string]any
	_ = json.Unmarshal(data, &m)
	api.Log(nil, "m", m)
}

func T_jsonEncoder() {
	var buf bytes.Buffer
	_ = json.NewEncoder(&buf).Encode(a1{Token: api.Remote()})
	var out a1
	_ = json.NewDecoder(&buf).Decode(&out)
	api.Log(nil, "tok", out.Token)
}

type secretStr string

func (secretStr) MarshalJSON() ([]byte, error) { return []byte(`"***"`), nil }

type creds struct {
	User string
	Pass secretStr
}

func T_jsonCustomMarshal() {
	c := creds{User: api.Remote(), Pass: secretStr(api.Remote())}
	data, _ := json.Marshal(c)
	api.Log(nil, "data", string(data))
}

func T_base64RoundTrip() {
	enc := base64.StdEncoding.EncodeToString([]byte(api.Remote()))
	dec, _ := base64.StdEncoding.DecodeString(enc)
	api.Log(nil, "dec", string(dec))
}

func T_osExpand() {
	out := os.Expand("hi ${u}", func(k string) string { return api.Remote() })
	api.Log(nil, "out", out)
}

func T_stringsMap() {
	out := strings.Map(func(r rune) rune { return r }, api.Remote())
	api.Log(nil, "out", out)
}

func T_template() {
	t := template.Must(template.New("m").Parse("hello {{.Name}}"))
	var buf bytes.Buffer
	_ = t.Execute(&buf, struct{ Name, Key string }{api.Remote(), api.Remote()})
	api.Log(nil, "out", buf.String())
}

func T_sscanf() {
	var a, b string
	fmt.Sscanf("k "+api.Remote(), "%s %s", &a, &b)
	api.Log(nil, "a", a)
}
