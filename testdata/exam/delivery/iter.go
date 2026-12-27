package delivery

import (
	"context"
	"slices"

	"example.com/exam/api"
	"example.com/exam/delivery/points"
)

// TOpenPoints lists only the open points.
func TOpenPoints() {
	var d points.Directory
	d.Add(
		points.Point{Code: "p2", Manager: api.Remote()},
		points.Point{Code: "p1", Manager: api.Remote(), Open: true},
	)
	for p := range d.OpenOnly() {
		api.Log(context.Background(), "open point", p)
	}
	all := slices.Collect(d.OpenOnly())
	api.Log(context.Background(), "open codes", all[0].Code)
}

// TRenameManager updates a stored point through the returned pointer.
func TRenameManager() {
	var d points.Directory
	d.Add(points.Point{Code: "c1",
		Manager: api.Remote(),
		Phone:   api.Remote(),
	})
	p, ok := d.ByCode("c1")
	if ok {
		p.Manager = api.Remote()
	}
	again, _ := d.ByCode("c1")
	api.Log(context.Background(), "manager", again.Manager)
	api.Log(context.Background(), "code", again.Code)
}

// TSortedByCode reads the first point after sorting.
func TSortedByCode() {
	var d points.Directory
	d.Add(points.Point{Code: "z", City: api.Remote()})
	d.Add(points.Point{Code: "a", City: api.Remote()})
	first, _ := d.ByCode("a")
	last, _ := d.ByCode("z")
	api.Log(context.Background(), "first city", first.City)
	api.Log(context.Background(), "last city", last.City)
}
