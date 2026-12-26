// Package reviews moderates and publishes product reviews.
package reviews

import (
	"sort"
	"strings"
)

// Review is a buyer review.
type Review struct {
	ID     string
	Author string
	Text   string
	Phone  string
	Stars  int
}

// Public is the published form of a review.
type Public struct {
	Author string
	Text   string
}

// Publish drops the private fields.
func Publish(r Review) Public {
	return Public{Author: r.Author, Text: r.Text}
}

// Moderator checks a review and may change it.
type Moderator func(Review) Review

// HideAuthor replaces the author name.
func HideAuthor(r Review) Review {
	r.Author = "buyer"
	return r
}

// Trim removes outer spaces of the text.
func Trim(r Review) Review {
	r.Text = strings.TrimSpace(r.Text)
	return r
}

// Compose applies moderators from left to right.
func Compose(ms ...Moderator) Moderator {
	return func(r Review) Review {
		for _, m := range ms {
			r = m(r)
		}
		return r
	}
}

// ByStars sorts reviews, best first.
type ByStars []Review

func (s ByStars) Len() int           { return len(s) }
func (s ByStars) Swap(i, j int)      { s[i], s[j] = s[j], s[i] }
func (s ByStars) Less(i, j int) bool { return s[i].Stars > s[j].Stars }

// Best returns the review with most stars.
func Best(list []Review) Review {
	c := append(ByStars(nil), list...)
	sort.Stable(c)
	return c[0]
}
