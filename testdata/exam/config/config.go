package config

import (
	"encoding/json"
	"strings"
)

type DB struct {
	Host     string `json:"host"`
	User     string `json:"user"`
	Password string `json:"password"`
}

type Config struct {
	Service string            `json:"service"`
	DB      DB                `json:"db"`
	Labels  map[string]string `json:"labels"`
}

// Redacted returns a copy that is safe to print.
func (c Config) Redacted() Config {
	c.DB.Password = "******"
	return c
}

type Provider interface {
	Lookup(key string) (string, bool)
}

type MapProvider map[string]string

func (m MapProvider) Lookup(key string) (string, bool) {
	v, ok := m[key]
	return v, ok
}

// Layered asks each provider in turn; the first hit wins.
type Layered []Provider

func (l Layered) Lookup(key string) (string, bool) {
	for _, p := range l {
		if v, ok := p.Lookup(key); ok {
			return v, true
		}
	}
	return "", false
}

func GetOr(p Provider, key, def string) string {
	if v, ok := p.Lookup(key); ok {
		return v
	}
	return def
}

func Parse(raw []byte) (Config, error) {
	var c Config
	err := json.Unmarshal(raw, &c)
	c.Service = strings.ToLower(c.Service)
	return c, err
}
