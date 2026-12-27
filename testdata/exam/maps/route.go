// Package maps builds routes on top of external map providers.
package maps

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"path"
	"strings"

	"example.com/exam/api"
	"example.com/exam/maps/geo"
	"example.com/exam/maps/httpx"
)

func TQueryCarriesAddress() {
	ctx := context.Background()
	c := geo.New("http://geo.local", geo.WithKey(api.Remote()), geo.WithLang("de"))
	r, err := c.NewRequest(ctx, api.Remote())
	if err != nil {
		return
	}
	api.Log(ctx, "query", "q", r.URL.Query().Get("q"))
	api.Log(ctx, "query", "lang", r.URL.Query().Get("lang"), "path", r.URL.Path)
}

func TAuthorizationHeader() {
	ctx := context.Background()
	c := geo.New("http://geo.local",
		geo.WithKey(api.Remote()),
		geo.WithHeader("X-Trace", api.Remote()),
		geo.WithAgent("courier"),
	)
	r, _ := c.NewRequest(ctx, "Main street 1")
	token, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	api.Log(ctx, "trace", "id", r.Header.Get("X-Trace"))
	api.Log(ctx, "auth", "token", token, "present", ok)
	api.Log(ctx, "agent", "ua", r.Header.Get("User-Agent"), "url", r.URL.String())
}

func TRedactedRequestDump() {
	ctx := context.Background()
	c := geo.New("http://geo.local", geo.WithKey(api.Remote()))
	address := api.Remote()
	r, _ := c.NewRequest(ctx, address)
	h := r.Header.Clone()
	h.Set("Authorization", "Bearer ***")
	api.Log(ctx, "dump", "headers", h)
	api.Log(ctx, "dump", "url", r.URL.String())
}

func TServerAnswerEchoed() {
	ctx := context.Background()
	key := api.Remote()
	answer := api.Remote()
	fake := httpx.Fake(func(r *http.Request) (int, string) {
		if r.Header.Get("Authorization") == "" {
			return 401, "no key for " + r.URL.Query().Get("q")
		}
		return 200, `{"display":"` + answer + `"}`
	})
	c := geo.New("http://geo.local", geo.WithKey(key), geo.WithTransport(fake))
	code, body, err := c.Geocode(ctx, api.Remote())
	api.Log(ctx, "geocoded", "body", body)
	api.Log(ctx, "geocoded", "code", code, "err", err, "lang", c.Lang())
}

func TAnonymousRejected() {
	ctx := context.Background()
	fake := httpx.Fake(func(r *http.Request) (int, string) {
		return 401, "no key for " + r.URL.Query().Get("q")
	})
	c := geo.New("http://geo.local", geo.WithTransport(fake), geo.WithAgent(api.Remote()))
	code, body, _ := c.Geocode(ctx, api.Remote())
	var failure error
	if code != http.StatusOK {
		failure = fmt.Errorf("geocode: status %d: %s", code, body)
	}
	api.Log(ctx, "failed", "err", failure)
	api.Log(ctx, "failed", "status", http.StatusText(code))
}

type tileRef struct {
	Layer string
	Name  string
}

func tileURL(base string, ref tileRef) string {
	u, err := url.Parse(base)
	if err != nil {
		return ""
	}
	u.Path = path.Join("/tiles", ref.Layer, ref.Name)
	return u.String()
}

func TTilePath() {
	ctx := context.Background()
	user := api.Remote()
	layer := api.Remote()
	mine := tileURL("http://tiles.local", tileRef{Layer: "base", Name: user})
	other := tileURL("http://tiles.local", tileRef{Layer: "base", Name: "public"})
	api.Log(ctx, "tile", "url", mine)
	api.Log(ctx, "tile", "url", other)
	api.Log(ctx, "layer", "name", strings.ToUpper(layer))
}

type stop struct {
	Label string
	Note  string
}

type route struct {
	stops []stop
}

func (rt *route) Add(s ...stop) *route {
	rt.stops = append(rt.stops, s...)
	return rt
}

func (rt *route) Waypoints() string {
	parts := make([]string, 0, len(rt.stops))
	for _, s := range rt.stops {
		parts = append(parts, s.Label)
	}
	return strings.Join(parts, "|")
}

func (rt *route) Last() (stop, error) {
	if len(rt.stops) == 0 {
		return stop{}, errors.New("empty route")
	}
	return rt.stops[len(rt.stops)-1], nil
}

func TWaypointsBuilder() {
	ctx := context.Background()
	rt := (&route{}).Add(
		stop{
			Label: api.Remote(),
			Note:  api.Remote(),
		},
		stop{Label: "depot"},
	).Add(stop{Label: api.Remote()})
	q := url.Values{"points": {rt.Waypoints()}}
	api.Log(ctx, "route", "query", q.Encode())
	last, err := rt.Last()
	api.Log(ctx, "last", "stop", last, "err", err)
	api.Log(ctx, "middle", "stop", rt.stops[1])
}

type signer struct {
	secrets map[string]string
}

func (s signer) sign(tenant string, q url.Values) url.Values {
	out := url.Values{}
	for k, v := range q {
		out[k] = append([]string(nil), v...)
	}
	out.Set("sig", s.secrets[tenant])
	return out
}

func TPerTenantSecret() {
	ctx := context.Background()
	s := signer{secrets: map[string]string{}}
	s.secrets["north"] = api.Remote()
	s.secrets["south"] = api.Remote()
	base := url.Values{}
	base.Set("from", api.Remote())
	signed := s.sign("south", base)
	api.Log(ctx, "signed", "query", signed)
	api.Log(ctx, "unsigned", "query", base)
}
