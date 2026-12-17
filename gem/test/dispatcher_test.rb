# frozen_string_literal: true

require "test_helper"

class DispatcherTest < Minitest::Test
  include RpcHelpers

  def test_describe_names_the_server_and_what_it_serves
    reply = rpc("describe")

    assert_equal "accepted", reply["outcome"]
    assert_equal "SolidMCP Dummy", reply.dig("describe", "server_info", "name")
    assert_equal [ 1 ], reply.dig("describe", "supported_versions")
  end

  def test_the_manifest_lists_tools_and_what_they_ask
    tools = rpc("manifest").dig("manifest", "tools").to_h { [ it.dig("definition", "name"), it["asks_for_input"] ] }

    assert_equal({ "add" => false, "plan_trip" => true, "whoami" => false }, tools)
  end

  def test_the_manifest_lists_prompts_resources_and_templates
    manifest = rpc("manifest")["manifest"]

    assert_equal [ "greeting" ], manifest["prompts"].map { it.dig("definition", "name") }
    assert_equal [ "notes://1" ], manifest["resources"].map { it.dig("definition", "uri") }
    assert_equal [ "notes://{id}" ], manifest["resource_templates"].map { it.dig("definition", "uriTemplate") }
  end

  def test_a_tools_only_profile_lists_no_prompts_or_resources
    ActionMCP.with_profile(:minimal) do
      dispatcher = SolidMCP::Dispatcher.new
      request = { "credentials" => {} }
      manifest = dispatcher.send(:manifest_of, dispatcher.send(:caller_session, request), request)

      assert_equal %w[add], manifest[:tools].map { it[:definition][:name] }
      assert_empty manifest[:prompts] + manifest[:resources] + manifest[:resource_templates]
    end
  end

  def test_dispatch_gets_a_prompt_and_reads_a_resource_as_the_caller
    prompt = rpc("dispatch", message: rpc_message("prompts/get", "name" => "greeting", "arguments" => { "name" => "Ada" }))
    read = rpc("dispatch", token: "alice-token", message: rpc_message("resources/read", "uri" => "notes://7"))

    assert_equal "Greet Ada", prompt.dig("response", "body", "result", "messages", 0, "content", "text")
    assert_equal "Note 7 for alice", read.dig("response", "body", "result", "contents", 0, "text")
  end

  def test_an_unknown_resource_names_its_uri
    reply = rpc("dispatch", message: rpc_message("resources/read", "uri" => "nope://1"))

    assert_equal -32_602, reply.dig("response", "body", "error", "code")
    assert_equal "nope://1", reply.dig("response", "body", "error", "data", "uri")
  end

  def test_dispatch_completes_a_prompt_argument
    reply = rpc("dispatch", message: rpc_message("completion/complete", "ref" => { "type" => "ref/prompt", "name" => "greeting" },
                                                                     "argument" => { "name" => "name", "value" => "a" }))

    assert_equal %w[Ada Alan], reply.dig("response", "body", "result", "completion", "values")
  end

  def test_identify_names_the_caller_and_its_manifest
    alice = rpc("identify", token: "alice-token")
    bob = rpc("identify", token: "bob-token")
    anonymous = rpc("identify")

    assert_equal "action_mcp", alice.dig("principal", "source")
    subjects = [ alice, bob, anonymous ].map { it.dig("principal", "subject") }
    assert_equal 3, subjects.uniq.size, "every caller is its own principal"
    assert_equal rpc("manifest", token: "alice-token")["manifest_digest"], alice["manifest_digest"]
  end

  def test_the_same_caller_is_the_same_principal
    assert_equal rpc("identify", token: "alice-token")["principal"], rpc("identify", token: "alice-token")["principal"]
  end

  def test_dispatch_runs_the_tool_as_the_caller
    assert_equal "alice", call_tool("whoami", token: "alice-token").dig("response", "body", "result", "content", 0, "text")
    assert_equal "anonymous", call_tool("whoami").dig("response", "body", "result", "content", 0, "text")
  end

  def test_dispatch_answers_with_actionmcps_result
    reply = call_tool("add", { x: 2, y: 3 })

    assert_equal 200, reply.dig("response", "status")
    assert_equal "5.0", reply.dig("response", "body", "result", "content", 0, "text")
  end

  def test_a_tool_that_asks_answers_input_required_then_finishes
    asked = call_tool("plan_trip").dig("response", "body", "result")
    assert_equal "input_required", asked["resultType"]

    done = call_tool("plan_trip", {}, requestState: asked["requestState"],
                                      inputResponses: { "input_0" => { "action" => "accept", "content" => { "city" => "Tanger" } } })

    assert_equal "Trip to Tanger", done.dig("response", "body", "result", "content", 0, "text")
  end

  def test_state_issued_to_one_caller_does_not_work_for_another
    asked = call_tool("plan_trip", token: "alice-token").dig("response", "body", "result")

    stolen = call_tool("plan_trip", {}, token: "bob-token", requestState: asked["requestState"],
                                        inputResponses: { "input_0" => { "action" => "accept", "content" => { "city" => "X" } } })

    assert_equal(-32_602, stolen.dig("response", "body", "error", "code"))
  end

  def test_an_unknown_token_is_denied_when_anonymous_access_is_off
    methods = ActionMCP.configuration.authentication_methods
    ActionMCP.configuration.authentication_methods = [ "bearer_token" ]

    reply = rpc("identify", token: "mallory-token")

    assert_equal "denied", reply["outcome"]
  ensure
    ActionMCP.configuration.authentication_methods = methods
  end

  def test_a_caller_never_inherits_the_previous_ones_identity_or_zone
    ActionMCP::Current.user = TokenIdentifier::User.new(id: "alice")
    Time.zone = "Tokyo"

    assert_equal "anonymous", call_tool("whoami").dig("response", "body", "result", "content", 0, "text")
    assert_equal Time.zone_default, Time.zone
  end

  def test_a_caller_never_inherits_the_previous_ones_profile
    ActionMCP.thread_profiles.value = :minimal

    tools = rpc("manifest").dig("manifest", "tools").map { it.dig("definition", "name") }

    assert_equal %w[add plan_trip whoami], tools.sort
  ensure
    ActionMCP.thread_profiles.value = nil
  end

  def rpc_message(method, params)
    { "jsonrpc" => "2.0", "id" => 1, "method" => method, "params" => params.merge("_meta" => STATELESS_META) }
  end

  def test_a_failing_operation_is_a_fault_not_an_exception
    reply = rpc("dispatch", message: "not a message")

    assert_equal "fault", reply["outcome"]
  end
end
