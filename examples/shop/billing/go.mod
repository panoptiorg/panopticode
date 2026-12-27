module example.com/shop/billing

go 1.24

require (
	example.com/shop/api v0.0.0
	go.uber.org/zap v1.28.0
	google.golang.org/grpc v1.69.2
)

require (
	go.uber.org/multierr v1.10.0 // indirect
	golang.org/x/net v0.30.0 // indirect
	golang.org/x/sys v0.26.0 // indirect
	golang.org/x/text v0.19.0 // indirect
	google.golang.org/genproto/googleapis/rpc v0.0.0-20241015192408-796eee8c2d53 // indirect
	google.golang.org/protobuf v1.36.1 // indirect
)

replace example.com/shop/api => ../api
