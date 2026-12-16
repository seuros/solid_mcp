# frozen_string_literal: true

require "test_helper"

# The fixtures the Rust edge reads: what Rails replies must satisfy them.
class ContractTest < Minitest::Test
  include RpcHelpers

  CONTRACT = JSON.parse(File.read(File.join(FIXTURES, "rpc", "contract.json")))

  def test_rails_serves_every_operation_the_edge_requires
    served = rpc("describe").dig("describe", "capabilities")

    assert_empty CONTRACT["required_capabilities"] - served
  end

  def test_accepted_replies_carry_what_the_edge_requires
    replies = {
      "describe" => rpc("describe"),
      "identify" => rpc("identify"),
      "manifest" => rpc("manifest"),
      "dispatch" => call_tool("add", { x: 1, y: 1 })
    }

    CONTRACT["accepted_fields"].each do |operation, fields|
      reply = replies.fetch(operation)
      assert_equal "accepted", reply["outcome"], operation
      assert_equal [ operation, "r-1", 1 ], reply.values_at("operation", "request_id", "version")
      fields.each { |field| refute_nil reply[field], "#{operation} without #{field}" }
    end
  end
end
