# frozen_string_literal: true

# The bay's rackup: the Rails app in the working directory, serving only SolidMCP's RPC endpoint.
require File.expand_path("config/environment", Dir.pwd)
require "solid_mcp/rpc_endpoint"

run SolidMCP::RpcEndpoint.new
