package wb3

import (
	"example.com/exam/api"
	"fmt"
	"strings"
)

func T_fprintfLocalPtr() {
	var buf strings.Builder
	p := &buf
	fmt.Fprint(p, api.Remote())
	api.Log(nil, "s", buf.String())
}
