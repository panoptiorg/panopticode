// Package points describes pick-up points.
package points

import (
	"iter"
	"slices"
	"strings"
)

// Point is a pick-up point.
type Point struct {
	Code    string
	City    string
	Manager string
	Phone   string
	Open    bool
}

// Directory is an ordered list of points.
type Directory struct {
	points []Point
}

// Add puts a point into the directory, ordered by code.
func (d *Directory) Add(p ...Point) {
	d.points = append(d.points, p...)
	slices.SortStableFunc(d.points, func(a, b Point) int { return strings.Compare(a.Code, b.Code) })
}

// OpenOnly walks the open points.
func (d *Directory) OpenOnly() iter.Seq[Point] {
	return func(yield func(Point) bool) {
		for _, p := range d.points {
			if !p.Open {
				continue
			}
			if !yield(p) {
				return
			}
		}
	}
}

// ByCode finds a point.
func (d *Directory) ByCode(code string) (*Point, bool) {
	i := slices.IndexFunc(d.points, func(p Point) bool { return p.Code == code })
	if i < 0 {
		return nil, false
	}
	return &d.points[i], true
}
