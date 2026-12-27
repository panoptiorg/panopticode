package reviews

import (
	"context"
	"encoding/json"
	"fmt"

	"example.com/exam/api"
)

// TPublishDropsPhone publishes without the phone.
func TPublishDropsPhone() {
	r := Review{
		ID:    "r1",
		Text:  api.Remote(),
		Phone: api.Remote(),
	}
	api.Log(context.Background(), "public", Publish(r))
	api.Log(context.Background(), "id", r.ID)
}

// TModerationChain hides the author before publishing.
func TModerationChain() {
	r := Review{
		Author: api.Remote(),
		Text:   "  " + api.Remote(),
	}
	out := Compose(Trim, HideAuthor)(r)
	api.Log(context.Background(), "moderated", out)
	api.Log(context.Background(), "draft author", r.Author)
}

// TBestReview picks the one with most stars.
func TBestReview() {
	list := []Review{
		{Stars: 2, Text: api.Remote()},
		{Stars: 5, Text: api.Remote()},
		{Stars: 4, Text: api.Remote()},
	}
	best := Best(list)
	api.Log(context.Background(), "best", best.Text)
	api.Log(context.Background(), "original first", list[0].Text)
}

// TAnonymousJSON unmarshals the incoming body into a smaller shape.
func TAnonymousJSON() {
	body := fmt.Sprintf(`{"text":%q,"phone":%q,"stars":3}`,
		api.Remote(),
		api.Remote())
	var in struct {
		Text  string `json:"text"`
		Stars int    `json:"stars"`
	}
	if err := json.Unmarshal([]byte(body), &in); err != nil {
		return
	}
	api.Log(context.Background(), "parsed", in)
	api.Log(context.Background(), "stars", in.Stars)
}
