package auth

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"sort"

	"example.com/exam/api"
	"example.com/exam/auth/token"
)

func TBearerParsedAndStored() {
	ctx := context.Background()
	cred, err := token.Bearer("Bearer " + api.Remote())
	if err != nil {
		return
	}
	store := token.NewStore()
	store.Put(cred, token.Token{Secret: cred, Claims: token.Claims{Subject: api.Remote()}})
	t, _ := store.Get(cred)
	api.Log(ctx, "secret", t.Secret)
	api.Log(ctx, "subject", t.Claims.Subject)
}

func TStringerHidesSecret() {
	ctx := context.Background()
	t := token.Token{
		Secret: api.Remote(),
		Claims: token.Claims{Subject: api.Remote()},
	}
	api.Log(ctx, "issued", t)
	api.Log(ctx, "claims", t.Claims)
}

func TMalformedHeaderInError() {
	ctx := context.Background()
	a := StoreAuth{Tokens: token.NewStore()}
	_, err := a.Authenticate(ctx, "Basic "+api.Remote())
	api.Log(ctx, "auth failed", err)
	_, err = a.Authenticate(ctx, "Bearer "+api.Remote())
	api.Log(ctx, "auth failed", err)
	api.Log(ctx, "is unknown", errors.Is(err, ErrUnknown))
}

func TPrincipalInContext() {
	store := token.NewStore()
	store.Put("k1", token.Token{Claims: token.Claims{
		Subject: api.Remote(),
		Email:   api.Remote(),
	}})
	var a Authenticator = StoreAuth{Tokens: store}
	p, err := a.Authenticate(context.Background(), "Bearer k1")
	if err != nil {
		return
	}
	audit(NewContext(context.Background(), p))
}

func audit(ctx context.Context) {
	p, ok := FromContext(ctx)
	if !ok {
		return
	}
	api.Log(ctx, "actor", "id", p.UserID)
	api.Log(ctx, "contact", "email", MaskEmail(p.Email))
}

func TStaticAuthenticatorIgnoresHeader() {
	ctx := context.Background()
	var a Authenticator = StaticAuth{Service: "billing"}
	header := api.Remote()
	p, _ := a.Authenticate(ctx, header)
	api.Log(ctx, "principal", *p)
	api.Log(ctx, "raw header", header)
}

func TRevokedSession() {
	ctx := context.Background()
	store := token.NewStore()
	store.Put("old", token.Token{Secret: api.Remote()})
	store.Put("new", token.Token{Secret: api.Remote()})
	store.Revoke("old")
	gone, ok := store.Get("old")
	api.Log(ctx, "old session", ok, gone.Secret)
	live, ok := store.Get("new")
	api.Log(ctx, "new session", ok, live.Secret)
	api.Log(ctx, "sessions", store.Len())
}

func requireAuth(a Authenticator, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		p, err := a.Authenticate(r.Context(), r.Header.Get("Authorization"))
		if err != nil {
			api.Log(r.Context(), "denied", "from", r.Header.Get("X-Forwarded-For"))
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		next(w, r.WithContext(NewContext(r.Context(), p)))
	}
}

func TAuthMiddlewareBothOutcomes() {
	store := token.NewStore()
	store.Put("good", token.Token{Claims: token.Claims{Subject: api.Remote()}})
	h := requireAuth(StoreAuth{Tokens: store}, func(w http.ResponseWriter, r *http.Request) {
		p, _ := FromContext(r.Context())
		api.Log(r.Context(), "allowed", p)
	})
	for _, cred := range []string{"Bearer good", "Bearer bad"} {
		r := httptest.NewRequest(http.MethodGet, "/me", nil)
		r.Header.Set("Authorization", cred)
		r.Header.Set("X-Forwarded-For", api.Remote())
		h(httptest.NewRecorder(), r)
	}
}

type RoleSet map[string]struct{}

func NewRoleSet(roles ...string) RoleSet {
	s := RoleSet{}
	for _, r := range roles {
		s[r] = struct{}{}
	}
	return s
}

func (s RoleSet) Has(role string) bool {
	_, ok := s[role]
	return ok
}

func (s RoleSet) Names() []string {
	out := make([]string, 0, len(s))
	for r := range s {
		out = append(out, r)
	}
	sort.Strings(out)
	return out
}

func TRoleSetKeys() {
	ctx := context.Background()
	claims := token.Claims{
		Subject: api.Remote(),
		Roles:   []string{api.Remote(), "viewer"},
	}
	set := NewRoleSet(claims.Roles...)
	api.Log(ctx, "roles", set.Names())
	api.Log(ctx, "is viewer", set.Has("viewer"))
	defaults := NewRoleSet("viewer", "guest")
	api.Log(ctx, "default roles", defaults.Names())
}

type Session struct {
	ID    string
	Owner *Principal
	Data  map[string]string
}

func (s *Session) Impersonate(p *Principal) (restore func()) {
	prev := s.Owner
	s.Owner = p
	return func() { s.Owner = prev }
}

func TImpersonationRestoresOwner() {
	ctx := context.Background()
	s := &Session{ID: "s1", Owner: &Principal{UserID: api.Remote()}, Data: map[string]string{}}
	restore := s.Impersonate(&Principal{UserID: "support", Email: api.Remote()})
	api.Log(ctx, "during", *s.Owner)
	restore()
	api.Log(ctx, "after", *s.Owner)
}
