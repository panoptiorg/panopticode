package records

import (
	"bufio"
	"bytes"
	"encoding/csv"
	"encoding/json"
	"fmt"
	"io"
	"strconv"
	"strings"

	"example.com/exam/api"
)

type contact struct {
	Name  string `json:"name"`
	Email string `json:"email,omitempty"`
	Note  string `json:"-"`
}

func writeCSV(w io.Writer, header []string, rows [][]string) error {
	cw := csv.NewWriter(w)
	if err := cw.Write(header); err != nil {
		return err
	}
	if err := cw.WriteAll(rows); err != nil {
		return err
	}
	cw.Flush()
	return cw.Error()
}

func TExportSelectedColumns() {
	people := []contact{{
		Name:  api.Remote(),
		Email: api.Remote(),
		Note:  api.Remote(),
	}}
	var rows [][]string
	for _, p := range people {
		rows = append(rows, []string{p.Name, "***"})
	}
	var buf bytes.Buffer
	if err := writeCSV(&buf, []string{"name", "email"}, rows); err != nil {
		return
	}
	api.Log(nil, "export file", buf.String())
}

func TImportCSV() {
	first := api.Remote()
	second := api.Remote()
	input := "id,comment\n1,\"" + first + "\"\n2,\"" + second + "\"\n"
	r := csv.NewReader(strings.NewReader(input))
	all, err := r.ReadAll()
	if err != nil {
		return
	}
	api.Log(nil, "header", all[0])
	api.Log(nil, "row one", all[1][1])
	api.Log(nil, "row two id", all[2][0])
}

func TJSONOmittedFields() {
	c := contact{Name: api.Remote(),
		Note: api.Remote()}
	b, err := json.Marshal(c)
	if err != nil {
		return
	}
	api.Log(nil, "document", string(b))
	var back contact
	if err := json.Unmarshal(b, &back); err != nil {
		return
	}
	api.Log(nil, "restored note", back.Note)
	api.Log(nil, "restored name", back.Name)
}

type secret string

func (secret) MarshalJSON() ([]byte, error) { return []byte(`"*****"`), nil }

type credentials struct {
	Login    string `json:"login"`
	Password secret `json:"password"`
}

func TCustomMarshaller() {
	c := credentials{Login: api.Remote(), Password: secret(
		api.Remote())}
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	if err := enc.Encode(c); err != nil {
		return
	}
	api.Log(nil, "encoded", buf.String())
	api.Log(nil, "login only", c.Login)
}

type entry struct {
	Kind  string `json:"kind"`
	Value string `json:"value"`
}

func readLines(r io.Reader) ([]entry, error) {
	var out []entry
	sc := bufio.NewScanner(r)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		var e entry
		if err := json.Unmarshal([]byte(line), &e); err != nil {
			return nil, fmt.Errorf("bad line %q: %w", line, err)
		}
		out = append(out, e)
	}
	return out, sc.Err()
}

func TNDJSONImport() {
	public := api.Remote()
	private := api.Remote()
	var src strings.Builder
	for _, e := range []entry{{"public", public}, {"private", private}} {
		b, _ := json.Marshal(e)
		src.Write(b)
		src.WriteString("\n")
	}
	got, err := readLines(strings.NewReader(src.String()))
	if err != nil {
		return
	}
	for _, e := range got {
		if e.Kind == "public" {
			api.Log(nil, "publish", e.Value)
		}
	}
	api.Log(nil, "count", strconv.Itoa(len(got)))
}

func TBrokenLineError() {
	good := api.Remote()
	bad := api.Remote()
	_, err := readLines(strings.NewReader("# header\n{broken " + bad + "\n"))
	api.Log(nil, "import error", err)
	ok, err := readLines(strings.NewReader(`{"kind":"a","value":"` + good + `"}`))
	api.Log(nil, "import ok", ok, err)
}

func TBufferedWriter() {
	var sink bytes.Buffer
	w := bufio.NewWriter(&sink)
	fmt.Fprintf(w, "user=%s;", api.Remote())
	w.Flush()
	api.Log(nil, "flushed", sink.String())
	sink.Reset()
	fmt.Fprintf(w, "token=%s;", api.Remote())
	api.Log(nil, "not yet flushed", sink.String())
}

func TDecodeIntoMap() {
	payload := map[string]any{
		"user":   map[string]any{"name": api.Remote(), "age": 30},
		"apiKey": api.Remote(),
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return
	}
	var doc struct {
		User struct {
			Name string `json:"name"`
		} `json:"user"`
	}
	if err := json.NewDecoder(bytes.NewReader(raw)).Decode(&doc); err != nil {
		return
	}
	api.Log(nil, "parsed", doc)
}

func exportJSON(v any) string {
	b, err := json.MarshalIndent(v, "", "  ")
	if err != nil {
		return err.Error()
	}
	return string(b)
}

func TSharedExporter() {
	internal := exportJSON(map[string]string{"host": api.Remote()})
	external := exportJSON(contact{Name: "support", Email: "help@example.com"})
	api.Log(nil, "external document", external)
	api.Log(nil, "internal document", internal)
}

func TFixedWidthParse() {
	line := strings.Join([]string{"ACC", api.Remote(),
		api.Remote()}, "|")
	var kind, rest, holder, memo string
	kind, rest, _ = strings.Cut("ACC|static-holder|static-memo", "|")
	holder, memo, _ = strings.Cut(rest, "|")
	api.Log(nil, "template record", kind, holder, memo)
	api.Log(nil, "raw record", line)
}
