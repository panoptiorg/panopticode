package catalog

import (
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"sort"
	"strings"

	"example.com/exam/api"
	"example.com/exam/catalog/repo"
)

type breadcrumbs []string

func (b breadcrumbs) path() string { return strings.Join(b, " / ") }

// TBreadcrumbPath joins a category chain and keeps the root apart.
func TBreadcrumbPath() {
	chain := breadcrumbs{"Home"}
	chain = append(chain, api.Remote())
	leaf := api.Remote()
	full := append(slices.Clone(chain), leaf)
	api.Log(context.Background(), "path", full.path())
	api.Log(context.Background(), "parent path", chain.path())
	api.Log(context.Background(), "root", chain[0])
}

// TAttributeMerge lays seller attributes over the reference ones.
func TAttributeMerge() {
	reference := map[string]string{
		"color":  api.Remote(),
		"weight": api.Remote(),
	}
	seller := map[string]string{"color": "black"}
	merged := maps.Clone(reference)
	maps.Copy(merged, seller)
	api.Log(context.Background(), "color", merged["color"])
	api.Log(context.Background(), "weight", merged["weight"])
	keys := slices.Sorted(maps.Keys(merged))
	api.Log(context.Background(), "keys", keys)
}

type exportRow struct {
	SKU      string `json:"sku"`
	Title    string `json:"title"`
	Supplier string `json:"-"`
	Comment  string `json:"comment,omitempty"`
}

// TFeedExport renders the feed without the supplier.
func TFeedExport() {
	row := exportRow{
		SKU:      "x-1",
		Title:    api.Remote(),
		Supplier: api.Remote(),
	}
	body, err := json.Marshal(row)
	if err != nil {
		return
	}
	api.Log(context.Background(), "feed row", string(body))
	var back exportRow
	if err := json.Unmarshal(body, &back); err != nil {
		return
	}
	api.Log(context.Background(), "parsed supplier", back.Supplier)
	api.Log(context.Background(), "parsed title", back.Title)
}

// TTagNormalization upper-cases tags and drops the internal ones.
func TTagNormalization() {
	p := repo.Product{SKU: "t", Tags: []string{
		"  " + api.Remote() + "  ",
		"int:" + api.Remote(),
		"sale",
	}}
	var public []string
	for _, tag := range p.Tags {
		if strings.HasPrefix(tag, "int:") {
			continue
		}
		public = append(public, strings.ToUpper(strings.TrimSpace(tag)))
	}
	sort.Strings(public)
	api.Log(context.Background(), "public tags", strings.Join(public, ","))
	api.Log(context.Background(), "summary", fmt.Sprintf("%s has tags", p.SKU))
}
