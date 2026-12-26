package staff

import (
	"encoding/json"
	"strings"
	"sync"

	"example.com/exam/api"
	"example.com/exam/staff/perm"
)

func TCardPerRole() {
	a := Account{
		Name:   api.Remote(),
		Email:  api.Remote(),
		Salary: api.Remote(),
	}
	api.Log(nil, "guest", cardFor(a, perm.Guest))
	api.Log(nil, "manager", cardFor(a, perm.Manager))
	api.Log(nil, "hr", cardFor(a, perm.HR))
}

func TStringerHidesSecret() {
	a := Account{Login: "dmitry", Email: api.Remote(),
		Secret: api.Remote()}
	api.Log(nil, "account", a)
	api.Log(nil, "login", a.Login)
}

func TDirectoryUpdateByPointer() {
	d := NewDirectory(
		Account{Login: "Oleg", Name: "Oleg", Email: "oleg@corp"},
		Account{Login: "Nina", Name: "Nina", Email: api.Remote()},
	)
	acc, err := d.Find("oleg")
	if err != nil {
		return
	}
	acc.Name = api.Remote()
	again, _ := d.Find("OLEG")
	other, _ := d.Find("nina")
	api.Log(nil, "oleg name", again.Name)
	api.Log(nil, "oleg mail", again.Email)
	api.Log(nil, "nina mail", other.Email)
}

func TUnknownLoginInError() {
	d := NewDirectory(Account{Login: "root", Secret: api.Remote()})
	_, err := d.Find(api.Remote())
	api.Log(nil, "lookup failed", err)
}

func TGrantsAreCopied() {
	base := perm.Grants{"office": api.Remote()}
	extended := base.With("vault", api.Remote())
	api.Log(nil, "base", base)
	api.Log(nil, "extended", extended)
	api.Log(nil, "vault in base", base["vault"])
}

type credential struct {
	Login string
	Token string
}

func (c *credential) redact() credential {
	cp := *c
	cp.Token = "[redacted]"
	return cp
}

func TRedactedCopyForLog() {
	c := &credential{Login: api.Remote(),
		Token: api.Remote()}
	safe := c.redact()
	api.Log(nil, "safe", safe)
	api.Log(nil, "raw login", c.Login)
}

type loginCounter struct {
	mu     sync.Mutex
	failed map[string][]string
}

func (l *loginCounter) fail(login, addr string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.failed[login] = append(l.failed[login], addr)
}

func TFailedLoginsCollectedConcurrently() {
	l := &loginCounter{failed: map[string][]string{}}
	attempts := []struct{ login, addr string }{
		{"anna", api.Remote()},
		{"boris", api.Remote()},
	}
	var wg sync.WaitGroup
	for _, at := range attempts {
		wg.Add(1)
		go func() {
			defer wg.Done()
			l.fail(at.login, at.addr)
		}()
	}
	wg.Wait()
	api.Log(nil, "anna", l.failed["anna"])
	api.Log(nil, "boris", l.failed["boris"])
	api.Log(nil, "total", len(l.failed))
}

type command interface{ run(a *Account) string }

type rename struct{ to string }

type setSalary struct{ amount string }

func (r rename) run(a *Account) string {
	a.Name = r.to
	return "renamed"
}

func (s setSalary) run(a *Account) string {
	a.Salary = s.amount
	return "salary set to " + s.amount
}

func TAdminCommands() {
	a := &Account{Login: "ira"}
	cmds := []command{rename{to: api.Remote()}, setSalary{
		amount: api.Remote()}}
	results := make([]string, len(cmds))
	for i, c := range cmds {
		results[i] = c.run(a)
	}
	api.Log(nil, "first", results[0])
	api.Log(nil, "second", results[1])
	api.Log(nil, "name", a.Name)
}

func TJSONHidesEmptyFields() {
	a := Account{Name: "Pavel", Email: api.Remote(),
		Salary: api.Remote()}
	manager, _ := json.Marshal(cardFor(a, perm.Manager))
	var back Card
	if err := json.Unmarshal(manager, &back); err != nil {
		return
	}
	api.Log(nil, "email", back.Email)
	api.Log(nil, "salary", back.Salary)
	api.Log(nil, "payload", string(manager))
}

func maskMail(mail, shown string) string {
	if strings.Contains(mail, "@") {
		return "***@" + shown
	}
	return "***"
}

func TMaskedContactList() {
	list := []Account{{Login: "a", Email: api.Remote() + "@corp",
		Name: api.Remote()}}
	var masked, names []string
	for _, a := range list {
		masked = append(masked, maskMail(a.Email, "corp"))
		names = append(names, a.Name)
	}
	api.Log(nil, "mails", masked)
	api.Log(nil, "names", strings.Join(names, ", "))
}
