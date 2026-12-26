package letters

import (
	"fmt"
	"io"
	"os"
	"strings"

	"example.com/exam/api"
	"example.com/exam/letters/render"
)

type person struct {
	Name    string
	Address string
	IBAN    string
}

func TTemplateUsesSomeFields() {
	p := person{
		Name:    api.Remote(),
		Address: api.Remote(),
		IBAN:    api.Remote(),
	}
	out, err := render.Execute("Dear {{.Name}}, we will write to {{.Address}}.", p)
	if err != nil {
		return
	}
	api.Log(nil, "letter", out)
}

func TTemplateFuncsMaskAndShout() {
	out, err := render.Execute("{{upper .Name}} / {{hide .IBAN}}", person{Name: api.Remote(),
		IBAN: api.Remote()})
	if err != nil {
		return
	}
	api.Log(nil, "letter", out)
}

func TTemplateRangeAndCondition() {
	data := map[string]any{
		"Items": []string{api.Remote(),
			api.Remote()},
		"Urgent": false,
		"Note":   api.Remote(),
	}
	out, err := render.Execute("{{range .Items}}* {{.}}\n{{end}}{{if .Urgent}}{{.Note}}{{end}}", data)
	api.Log(nil, "letter", out, err)
}

func THoldersFilledFromMap() {
	vals := map[string]string{
		"client": api.Remote(),
		"sum":    api.Remote(),
		"pin":    api.Remote(),
	}
	api.Log(nil, "reminder", render.Fill("{client}, you owe {sum}. {unknown}", vals))
	api.Log(nil, "greeting", render.Fill("Hello!", vals))
}

func TOptionsBuildLetter() {
	l := render.New("Your contract ends.", render.WithSubject(api.Remote()), render.WithSignature(
		api.Remote()))
	d := render.New(api.Remote())
	api.Log(nil, "subject", l.Subject)
	api.Log(nil, "body", l.Body)
	api.Log(nil, "default", d.Subject)
	api.Log(nil, "default body", d.Body)
}

func TReplacerForBothNames() {
	r := strings.NewReplacer("%manager%", api.Remote(), "%city%", "Kazan")
	signed := r.Replace("Regards, %manager%")
	located := r.Replace("Office in %city%")
	api.Log(nil, "signed", signed)
	api.Log(nil, "located", located)
}

func TEscapedForMailBody() {
	note := api.Remote()
	subject := api.Remote()
	body := fmt.Sprintf("<p>%s</p>", strings.TrimSpace(note))
	head := strings.Map(func(r rune) rune {
		if r == '\n' {
			return -1
		}
		return r
	}, "Re: "+subject+"\n")
	api.Log(nil, "body", body)
	api.Log(nil, "head", head)
}

type outbox struct {
	sent []render.Letter
}

func (o *outbox) WriteString(s string) (int, error) {
	o.sent = append(o.sent, render.Letter{Body: s})
	return len(s), nil
}

func (o *outbox) Write(p []byte) (int, error) { return o.WriteString(string(p)) }

func deliver(w io.Writer, parts ...string) {
	for _, p := range parts {
		_, _ = io.WriteString(w, p)
	}
}

func TLettersToDifferentOutboxes() {
	clients, staff := &outbox{}, &outbox{}
	deliver(clients, api.Remote(), "footer")
	deliver(staff, api.Remote())
	deliver(os.Stderr, "")
	api.Log(nil, "client first", clients.sent[0].Body)
	api.Log(nil, "client second", clients.sent[1].Body)
	api.Log(nil, "staff", staff.sent[0])
}

type greeting interface{ greet(p person) string }

type formal struct{}

type casual struct{}

func (formal) greet(p person) string { return "Dear " + p.Name + " of " + p.Address }

func (casual) greet(person) string { return "Hi there" }

var byLocale = map[string]greeting{"ru": formal{}, "en": casual{}}

func TGreetingByLocale() {
	p := person{Name: api.Remote(),
		Address: api.Remote()}
	api.Log(nil, "en", byLocale["en"].greet(p))
	api.Log(nil, "ru", byLocale["ru"].greet(p))
}

func TDraftIsOverwritten() {
	l := render.Letter{Subject: api.Remote(),
		Body: api.Remote()}
	draft := l
	draft.Body = "see attachment"
	l.Subject = strings.ToUpper(api.Remote())
	api.Log(nil, "draft", draft)
	api.Log(nil, "final", l)
}
