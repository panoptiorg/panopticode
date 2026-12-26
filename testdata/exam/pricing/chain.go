package pricing

import (
	"context"

	"example.com/exam/api"
	"example.com/exam/pricing/rules"
)

// TPercentLabel puts the campaign name into the label.
func TPercentLabel() {
	rule := rules.Percent{Value: 10, Campaign: api.Remote()}
	base := rules.Price{Amount: 1000, Source: api.Remote()}
	out := rule.Apply(base)
	api.Log(context.Background(), "label", out.Label)
	api.Log(context.Background(), "source", out.Source)
	api.Log(context.Background(), "amount", out.Amount)
}

// TFixedKeepsLabel shows that the reason of a fixed discount stays inside the rule.
func TFixedKeepsLabel() {
	rule := rules.Fixed{Sum: 50, Reason: api.Remote()}
	out := rules.Chain(rules.Price{Amount: 500, Label: api.Remote()}, rule)
	api.Log(context.Background(), "priced", out)
	api.Log(context.Background(), "rule", rule)
}

// TOverrideDropsPrevious replaces the whole price by the partner one.
func TOverrideDropsPrevious() {
	list := []rules.Rule{
		rules.Percent{Value: 5, Campaign: api.Remote()},
		&rules.Override{Partner: api.Remote(), Amount: 90},
	}
	out := rules.Chain(rules.Price{Amount: 100, Source: api.Remote()}, list...)
	api.Log(context.Background(), "final price", out)
	api.Log(context.Background(), "rule count", len(list), out.Amount)
}

// TRuleByKind picks a rule from a registry of constructors.
func TRuleByKind() {
	registry := map[string]func(name string) rules.Rule{
		"percent": func(n string) rules.Rule { return rules.Percent{Value: 1, Campaign: n} },
		"fixed":   func(n string) rules.Rule { return rules.Fixed{Sum: 1, Reason: n} },
	}
	loud := registry["percent"](api.Remote())
	quiet := registry["fixed"](api.Remote())
	a := loud.Apply(rules.Price{Amount: 10})
	b := quiet.Apply(rules.Price{Amount: 10, Label: "base"})
	api.Log(context.Background(), "percent label", a.Label)
	api.Log(context.Background(), "fixed label", b.Label)
}
